//! The monthly spending cap for cloud models.
//!
//! The month is the calendar month in the PC's local time. A request may go
//! ahead only if its worst-case cost (the prompt plus the longest reply it
//! may ask for) fits in what is left of the cap, counting the worst case of
//! requests still running. An estimate exactly equal to what is left is
//! allowed. Real costs are recorded when each reply ends, so the cap is
//! never exceeded by OMNIA's own requests.

use std::sync::{Arc, Mutex};

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use omnia_store::{Store, StoreError};

/// Billionths of a US dollar per cent.
pub const NANO_PER_CENT: i64 = 10_000_000;

/// Where this month's cap stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub cap_nano: i64,
    /// Recorded spending this month.
    pub spent_nano: i64,
    /// Worst-case cost of cloud replies still being written.
    pub reserved_nano: i64,
    /// When this month began and the next begins, Unix ms.
    pub month_start_ms: i64,
    pub next_month_ms: i64,
}

impl Budget {
    pub fn left_nano(&self) -> i64 {
        (self.cap_nano - self.spent_nano - self.reserved_nano).max(0)
    }
    pub fn reached(&self) -> bool {
        self.left_nano() == 0
    }
    pub fn allows(&self, worst_case_nano: i64) -> bool {
        worst_case_nano <= self.left_nano()
    }
}

/// A request's worst case would go over the cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverCap {
    pub budget: Budget,
    pub worst_case_nano: i64,
}

/// Tracks reservations for cloud replies in progress.
#[derive(Default)]
pub struct Spending {
    reserved: Arc<Mutex<i64>>,
}

/// Holds a worst-case amount against the cap until dropped.
#[derive(Debug)]
pub struct Reservation {
    amount: i64,
    reserved: Arc<Mutex<i64>>,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        *lock(&self.reserved) -= self.amount;
    }
}

impl Spending {
    /// This month's budget, with `cap_nano` as the cap.
    pub fn budget(&self, store: &Store, cap_nano: i64, now_ms: i64) -> Result<Budget, StoreError> {
        let (month_start_ms, next_month_ms) = month_bounds(&Local, now_ms);
        let (spent_nano, _) = store.usage_total_since(month_start_ms)?;
        Ok(Budget { cap_nano, spent_nano, reserved_nano: *lock(&self.reserved), month_start_ms, next_month_ms })
    }

    /// Checks the cap and holds `worst_case_nano` against it, in one step,
    /// so two requests at once cannot both take the last of the budget.
    pub fn reserve(
        &self,
        store: &Store,
        cap_nano: i64,
        now_ms: i64,
        worst_case_nano: i64,
    ) -> Result<Result<Reservation, OverCap>, StoreError> {
        let (month_start_ms, next_month_ms) = month_bounds(&Local, now_ms);
        let (spent_nano, _) = store.usage_total_since(month_start_ms)?;
        let mut reserved = lock(&self.reserved);
        let budget = Budget { cap_nano, spent_nano, reserved_nano: *reserved, month_start_ms, next_month_ms };
        if !budget.allows(worst_case_nano) {
            return Ok(Err(OverCap { budget, worst_case_nano }));
        }
        *reserved += worst_case_nano;
        Ok(Ok(Reservation { amount: worst_case_nano, reserved: self.reserved.clone() }))
    }
}

/// The start of the calendar month containing `now_ms`, and of the next
/// one, in `tz`, as Unix ms.
pub fn month_bounds<Tz: TimeZone>(tz: &Tz, now_ms: i64) -> (i64, i64) {
    let today = tz.timestamp_millis_opt(now_ms).earliest().map(|d| d.date_naive()).unwrap_or_default();
    let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    }
    .unwrap_or(first);
    (local_midnight_ms(tz, first), local_midnight_ms(tz, next))
}

/// Midnight at the start of `day` in `tz`. Where a clock change skips
/// midnight, the first moment of the day that exists.
fn local_midnight_ms<Tz: TimeZone>(tz: &Tz, day: NaiveDate) -> i64 {
    (0..=3)
        .find_map(|hour| day.and_hms_opt(hour, 0, 0).and_then(|t| tz.from_local_datetime(&t).earliest()))
        .map(|d| d.timestamp_millis())
        .unwrap_or_default()
}

fn lock(m: &Mutex<i64>) -> std::sync::MutexGuard<'_, i64> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};
    use omnia_store::UsageRow;

    fn ms(tz: &impl TimeZone, y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        tz.with_ymd_and_hms(y, m, d, h, min, 0).single().unwrap().timestamp_millis()
    }

    #[test]
    fn the_month_rolls_over_at_local_midnight() {
        let rome = FixedOffset::east_opt(3600).unwrap();
        // 31 Dec 23:30 in Rome is still December there, but 22:30 UTC.
        let late = ms(&rome, 2026, 12, 31, 23, 30);
        assert_eq!(month_bounds(&rome, late), (ms(&rome, 2026, 12, 1, 0, 0), ms(&rome, 2027, 1, 1, 0, 0)));
        // One hour later it is January in Rome.
        let new_year = ms(&rome, 2027, 1, 1, 0, 30);
        assert_eq!(month_bounds(&rome, new_year).0, ms(&rome, 2027, 1, 1, 0, 0));
        // The same instant is still December 31 in New York.
        let new_york = FixedOffset::west_opt(5 * 3600).unwrap();
        assert_eq!(month_bounds(&new_york, new_year).0, ms(&new_york, 2026, 12, 1, 0, 0));
        assert_eq!(
            month_bounds(&Utc, ms(&Utc, 2028, 2, 29, 12, 0)),
            (ms(&Utc, 2028, 2, 1, 0, 0), ms(&Utc, 2028, 3, 1, 0, 0))
        );
    }

    #[test]
    fn a_request_that_exactly_fits_is_allowed_and_one_more_nano_is_not() {
        let budget =
            Budget { cap_nano: 1_000, spent_nano: 400, reserved_nano: 100, month_start_ms: 0, next_month_ms: 1 };
        assert_eq!(budget.left_nano(), 500);
        assert!(budget.allows(500));
        assert!(!budget.allows(501));
        let over = Budget { spent_nano: 2_000, ..budget };
        assert_eq!(over.left_nano(), 0, "never negative");
        assert!(over.reached());
    }

    #[test]
    fn reservations_hold_budget_until_the_reply_ends() {
        let store = Store::open_in_memory().unwrap();
        let spending = Spending::default();
        let now = Local::now().timestamp_millis();
        let first = spending.reserve(&store, 1_000, now, 600).unwrap().unwrap();
        let refused = spending.reserve(&store, 1_000, now, 600).unwrap().unwrap_err();
        assert_eq!(refused.budget.left_nano(), 400, "the running request's worst case is held");
        drop(first);
        let second = spending.reserve(&store, 1_000, now, 600).unwrap();
        assert!(second.is_ok(), "released when the first one ended");
    }

    #[test]
    fn only_this_months_spending_counts() {
        let store = Store::open_in_memory().unwrap();
        let now = Local::now().timestamp_millis();
        let (start, _) = month_bounds(&Local, now);
        let row = |id: &str, at_ms: i64, cost: i64| UsageRow {
            id: id.into(),
            at_ms,
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            conversation_id: None,
            message_id: None,
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_nano_usd: cost,
            estimated: false,
        };
        store.insert_usage(&row("last-month", start - 1, 900)).unwrap();
        store.insert_usage(&row("this-month", start, 300)).unwrap();
        let budget = Spending::default().budget(&store, 1_000, now).unwrap();
        assert_eq!(budget.spent_nano, 300);
        assert_eq!(budget.left_nano(), 700);
    }
}
