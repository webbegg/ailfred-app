//! When a routine runs: a local time on some weekdays, in the Mac's time zone. A slot is one
//! day's run; it runs once, on time or caught up later (the Mac asleep, Ailfred not running),
//! never twice. Pure: the time zone comes in as a [`Zone`], so tests pick theirs.

use std::fmt;

/// Seconds in a day.
pub const DAY_SECS: i64 = 86_400;
/// How late a slot may still run (caught up on wake or launch): 3 hours.
pub const CATCH_UP: i64 = 3 * 3600;
/// A slot run this soon after its time is on time; later, it's caught up, and only if the
/// routine hasn't run that day at all.
pub const ON_TIME: i64 = 120;
/// How many more times a slot is tried after its run failed for a passing reason.
pub const RETRIES: u32 = 2;
/// How long after a failed try the next one starts.
pub const RETRY_AFTER: i64 = 5 * 60;

/// A day on the calendar (proleptic Gregorian).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    /// The day `days` after 1970-01-01 (Howard Hinnant's algorithm).
    pub fn from_days(days: i64) -> Day {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Day { year, month, day }
    }

    /// Days since 1970-01-01.
    pub fn days(self) -> i64 {
        let (month, day) = (i64::from(self.month), i64::from(self.day));
        let year = i64::from(self.year) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let yoe = year.rem_euclid(400);
        let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Monday 0 … Sunday 6.
    pub fn weekday(self) -> u32 {
        // 1970-01-01 was a Thursday.
        (self.days() + 3).rem_euclid(7) as u32
    }

    /// `n` days later (earlier, negative).
    pub fn plus(self, n: i64) -> Day {
        Day::from_days(self.days() + n)
    }

    /// `YYYY-MM-DD`, a real day only.
    pub fn parse(text: &str) -> Option<Day> {
        let mut parts = text.split('-');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || year.len() != 4 || month.len() != 2 || day.len() != 2 || !text.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return None;
        }
        let day = Day { year: year.parse().ok()?, month: month.parse().ok()?, day: day.parse().ok()? };
        (Day::from_days(day.days()) == day).then_some(day)
    }

    /// "Tue 25 Nov".
    pub fn label(self) -> String {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{} {} {}", Weekdays::SHORT[self.weekday() as usize], self.day, MONTHS[(self.month as usize).clamp(1, 12) - 1])
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// A time zone: how far ahead of UTC local time is at an instant (seconds; Unix time in).
pub trait Zone {
    fn offset(&self, utc: i64) -> i64;
}

/// A zone that never changes its clocks.
pub struct Fixed(pub i64);

impl Zone for Fixed {
    fn offset(&self, _: i64) -> i64 {
        self.0
    }
}

/// The Mac's own time zone, as the C library has it (`localtime_r`, its rules for each instant).
pub struct Local;

impl Zone for Local {
    fn offset(&self, utc: i64) -> i64 {
        let time = utc as libc::time_t;
        // SAFETY: `tm` is plain data the call fills in; both pointers are valid for it.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// Instant `utc` as a local day and minute of that day.
pub fn local(zone: &dyn Zone, utc: i64) -> (Day, u32) {
    let wall = utc + zone.offset(utc);
    (Day::from_days(wall.div_euclid(DAY_SECS)), (wall.rem_euclid(DAY_SECS) / 60) as u32)
}

/// The instants local wall time `minute` (of the day, from 0) on `day` names, earliest first:
/// none on a day the clocks skip it, two on one they repeat it.
pub fn instants(zone: &dyn Zone, day: Day, minute: u32) -> Vec<i64> {
    at_wall(zone, day.days() * DAY_SECS + i64::from(minute) * 60)
}

/// The instants whose local wall time is `wall` (seconds, as if local time were UTC). The
/// offsets a day either side are the ones before and after any change of the clocks near it.
fn at_wall(zone: &dyn Zone, wall: i64) -> Vec<i64> {
    let mut found: Vec<i64> = [zone.offset(wall - DAY_SECS), zone.offset(wall), zone.offset(wall + DAY_SECS)]
        .into_iter()
        .map(|offset| wall - offset)
        .filter(|&utc| utc + zone.offset(utc) == wall)
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// When the slot at `minute` on `day` comes: the first of its instants; one the clocks skip
/// runs at the next minute that exists.
pub fn slot_at(zone: &dyn Zone, day: Day, minute: u32) -> i64 {
    let wall = day.days() * DAY_SECS + i64::from(minute) * 60;
    (0..24 * 60)
        .find_map(|later| at_wall(zone, wall + later * 60).first().copied())
        // No zone skips a whole day; should one, the wall time as if at the day's offset.
        .unwrap_or_else(|| wall - zone.offset(wall))
}

/// The weekdays a routine runs on: bit 0 Monday … bit 6 Sunday.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Weekdays(pub u8);

impl Weekdays {
    pub const WEEKDAYS: Weekdays = Weekdays(0b001_1111);
    pub const EVERY_DAY: Weekdays = Weekdays(0b111_1111);
    /// Their names in files, Monday first.
    pub const NAMES: [&'static str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    /// Their names in the UI.
    pub const SHORT: [&'static str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

    pub fn has(self, weekday: u32) -> bool {
        weekday < 7 && self.0 & (1 << weekday) != 0
    }

    /// The same, with `weekday` on or off.
    pub fn with(self, weekday: u32, on: bool) -> Weekdays {
        if weekday >= 7 {
            return self;
        }
        if on { Weekdays(self.0 | 1 << weekday) } else { Weekdays(self.0 & !(1 << weekday)) }
    }

    /// Their [`Weekdays::NAMES`], Monday first.
    pub fn names(self) -> Vec<&'static str> {
        (0..7).filter(|&d| self.has(d)).map(|d| Weekdays::NAMES[d as usize]).collect()
    }

    /// From [`Weekdays::NAMES`] (any case); others are left out.
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Weekdays {
        names.into_iter().filter_map(|n| Weekdays::NAMES.iter().position(|m| m.eq_ignore_ascii_case(n))).fold(Weekdays(0), |w, d| w.with(d as u32, true))
    }

    /// "Weekdays", "Every day", "Weekends", "Never" or the days ("Mon, Wed").
    pub fn label(self) -> String {
        match self.0 & 0x7f {
            0 => "Never".into(),
            0b001_1111 => "Weekdays".into(),
            0b111_1111 => "Every day".into(),
            0b110_0000 => "Weekends".into(),
            _ => (0..7).filter(|&d| self.has(d)).map(|d| Weekdays::SHORT[d as usize]).collect::<Vec<_>>().join(", "),
        }
    }
}

/// A local time on some weekdays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// Minutes after local midnight, 0 to 1439.
    pub minute: u32,
    pub days: Weekdays,
}

impl Schedule {
    /// `HH:MM`, 24-hour: its minute of the day.
    pub fn parse_time(text: &str) -> Option<u32> {
        let (hour, minute) = text.trim().split_once(':')?;
        let digits = |s: &str| !s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(hour) || minute.len() != 2 || !digits(minute) {
            return None;
        }
        let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
        (hour < 24 && minute < 60).then_some(hour * 60 + minute)
    }

    /// Its time as `HH:MM`.
    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.minute / 60, self.minute % 60)
    }

    /// The slot to run at `now`, if one is due: the latest slot that came, less than
    /// [`CATCH_UP`] ago, not run yet (`last_slot`, the last day's slot run) and with no run of
    /// the routine since its time (`last_run`); caught up (more than [`ON_TIME`] late), only if
    /// the routine didn't run that day at all. Its day and instant.
    pub fn due(&self, zone: &dyn Zone, now: i64, last_slot: Option<Day>, last_run: Option<i64>) -> Option<(Day, i64)> {
        let (last_slot, last_run) = known(zone, now, last_slot, last_run);
        // The latest slot that came: it, or none (an older one isn't caught up).
        let (day, at) = self.latest(zone, now)?;
        let fresh = now < at + CATCH_UP && last_slot.is_none_or(|s| s < day) && last_run.is_none_or(|r| r < at);
        let late = now - at > ON_TIME;
        let ran_that_day = last_run.is_some_and(|r| local(zone, r).0 == day);
        (fresh && !(late && ran_that_day)).then_some((day, at))
    }

    /// The latest slot that came by `now`, less than [`CATCH_UP`] of local days back: its day
    /// and instant.
    fn latest(&self, zone: &dyn Zone, now: i64) -> Option<(Day, i64)> {
        let (today, _) = local(zone, now);
        let (first, _) = local(zone, now - CATCH_UP);
        let mut day = today;
        while day >= first {
            if self.days.has(day.weekday()) {
                let at = slot_at(zone, day, self.minute);
                if at <= now {
                    return Some((day, at));
                }
            }
            day = day.plus(-1);
        }
        None
    }

    /// The slot to try again at `now`, if one is: the latest slot, still within [`CATCH_UP`],
    /// already tried (`last_slot`) fewer than 1 + [`RETRIES`] times (`tries`), its last try
    /// started at `failed` (since the slot came) and failed for a passing reason
    /// (`run::transient`), at least [`RETRY_AFTER`] ago. A slot whose run went well, or failed
    /// for good, has no `failed` and isn't tried again. Its day and instant.
    pub fn retry(&self, zone: &dyn Zone, now: i64, last_slot: Option<Day>, tries: u32, failed: Option<i64>) -> Option<(Day, i64)> {
        let (last_slot, failed) = known(zone, now, last_slot, failed);
        let (day, at) = self.latest(zone, now)?;
        let again = now < at + CATCH_UP && last_slot == Some(day) && tries <= RETRIES && failed.is_some_and(|ran| ran >= at && now >= ran + RETRY_AFTER);
        again.then_some((day, at))
    }

    /// When it runs next: `now`, if a slot is due; else the next slot to come (within a week).
    /// None on no weekday.
    pub fn next(&self, zone: &dyn Zone, now: i64, last_slot: Option<Day>, last_run: Option<i64>) -> Option<i64> {
        if self.due(zone, now, last_slot, last_run).is_some() {
            return Some(now);
        }
        let (last_slot, _) = known(zone, now, last_slot, last_run);
        let (today, _) = local(zone, now);
        (0..=8).map(|n| today.plus(n)).filter(|day| self.days.has(day.weekday()) && last_slot.is_none_or(|s| s < *day)).map(|day| slot_at(zone, day, self.minute)).find(|&at| at > now)
    }
}

/// How long after the Mac wakes nothing runs: its network comes back first.
pub const SETTLE: i64 = 60;

/// Whether a slot that came waits at `now` for the network, the Mac having woken at `woke`.
pub fn settling(woke: Option<i64>, now: i64) -> bool {
    woke.is_some_and(|woke| (woke..woke + SETTLE).contains(&now))
}

/// The last slot run and the last run's start as the schedule may trust them at `now`: one in
/// the future (the clock was ahead, then set back) is unknown, so it blocks nothing.
fn known(zone: &dyn Zone, now: i64, last_slot: Option<Day>, last_run: Option<i64>) -> (Option<Day>, Option<i64>) {
    let (today, _) = local(zone, now);
    (last_slot.filter(|s| *s <= today), last_run.filter(|r| *r <= now))
}

/// Instant `utc` in local time, for people: "Tue 25 Nov 08:30".
pub fn describe(zone: &dyn Zone, utc: i64) -> String {
    let (day, minute) = local(zone, utc);
    format!("{} {:02}:{:02}", day.label(), minute / 60, minute % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Central European time in 2026: UTC+1, UTC+2 from 29 Mar 01:00 UTC to 25 Oct 01:00 UTC.
    struct Berlin;

    const SPRING: i64 = 1_774_746_000; // 2026-03-29 01:00 UTC: 02:00 local becomes 03:00
    const AUTUMN: i64 = 1_792_890_000; // 2026-10-25 01:00 UTC: 03:00 local becomes 02:00

    impl Zone for Berlin {
        fn offset(&self, utc: i64) -> i64 {
            if (SPRING..AUTUMN).contains(&utc) { 7200 } else { 3600 }
        }
    }

    fn day(y: i32, m: u32, d: u32) -> Day {
        Day { year: y, month: m, day: d }
    }

    /// Unix time of a UTC wall time.
    fn utc(d: Day, h: i64, min: i64) -> i64 {
        d.days() * DAY_SECS + h * 3600 + min * 60
    }

    const BRIEF: Schedule = Schedule { minute: 8 * 60 + 30, days: Weekdays::WEEKDAYS };

    #[test]
    fn days_count_from_1970_and_know_their_weekday() {
        assert_eq!(Day::from_days(0), day(1970, 1, 1));
        assert_eq!(day(1970, 1, 1).weekday(), 3, "a Thursday");
        assert_eq!(day(2026, 11, 25).weekday(), 2, "a Wednesday");
        assert_eq!(day(2024, 2, 29).plus(1), day(2024, 3, 1));
        assert_eq!(day(2026, 1, 1).plus(-1), day(2025, 12, 31));
        for n in [-800_000, -1, 0, 1, 20_417, 60_000] {
            assert_eq!(Day::from_days(n).days(), n);
        }
        assert_eq!(Day::parse("2026-11-25"), Some(day(2026, 11, 25)));
        assert_eq!(day(2026, 11, 25).to_string(), "2026-11-25");
        for bad in ["2026-02-30", "2026-13-01", "25/11/2026", "", "2026-11-25x"] {
            assert_eq!(Day::parse(bad), None, "{bad}");
        }
        assert_eq!(day(2026, 11, 24).label(), "Tue 24 Nov");
    }

    #[test]
    fn a_time_is_hh_mm_on_a_24_hour_clock() {
        assert_eq!(Schedule::parse_time("08:30"), Some(510));
        assert_eq!(Schedule::parse_time(" 8:05 "), Some(485));
        assert_eq!(Schedule::parse_time("23:59"), Some(1439));
        for bad in ["24:00", "8", "08:60", "-1:00", "aa:bb", "08:30:00", ""] {
            assert_eq!(Schedule::parse_time(bad), None, "{bad}");
        }
        assert_eq!(BRIEF.time(), "08:30");
        assert_eq!(Weekdays::WEEKDAYS.label(), "Weekdays");
        assert_eq!(Weekdays(0b101).label(), "Mon, Wed");
        assert_eq!(Weekdays::from_names(["Mon", "wed", "nope"]), Weekdays(0b101));
        assert_eq!(Weekdays(0b101).names(), ["mon", "wed"]);
    }

    #[test]
    fn local_time_follows_the_zones_offset_at_each_instant() {
        let winter = utc(day(2026, 1, 15), 7, 30);
        assert_eq!(local(&Berlin, winter), (day(2026, 1, 15), 8 * 60 + 30));
        let summer = utc(day(2026, 7, 15), 6, 30);
        assert_eq!(local(&Berlin, summer), (day(2026, 7, 15), 8 * 60 + 30));
        assert_eq!(local(&Fixed(-5 * 3600), utc(day(2026, 1, 1), 2, 0)), (day(2025, 12, 31), 21 * 60), "behind UTC, the day before");
        assert_eq!(describe(&Berlin, winter), "Thu 15 Jan 08:30");
    }

    #[test]
    fn the_macs_own_zone_agrees_with_the_c_librarys_local_time() {
        let now = 1_795_000_000;
        let (d, minute) = local(&Local, now);
        let t = now as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        assert!(!unsafe { libc::localtime_r(&t, &mut tm) }.is_null());
        assert_eq!((d.year, d.month, d.day), (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32));
        assert_eq!(minute, (tm.tm_hour * 60 + tm.tm_min) as u32);
    }

    #[test]
    fn a_local_time_the_clocks_skip_runs_at_the_next_minute_that_exists() {
        // 29 Mar: 02:00 to 02:59 never happen.
        let spring = day(2026, 3, 29);
        assert!(instants(&Berlin, spring, 2 * 60 + 30).is_empty());
        assert_eq!(slot_at(&Berlin, spring, 2 * 60 + 30), SPRING, "03:00 local, the first minute after the gap");
        assert_eq!(slot_at(&Berlin, spring, 8 * 60 + 30), utc(spring, 6, 30), "summer time already");
    }

    #[test]
    fn a_local_time_the_clocks_repeat_runs_once_at_its_first_instant() {
        // 25 Oct: 02:00 to 02:59 happen twice.
        let autumn = day(2026, 10, 25);
        let twice = instants(&Berlin, autumn, 2 * 60 + 30);
        assert_eq!(twice, [AUTUMN - 1800, AUTUMN + 1800]);
        let every_day = Schedule { minute: 2 * 60 + 30, days: Weekdays::EVERY_DAY };
        assert_eq!(every_day.due(&Berlin, AUTUMN - 1800, None, None), Some((autumn, AUTUMN - 1800)));
        // Run at the first: the second 02:30 is the same slot.
        assert_eq!(every_day.due(&Berlin, AUTUMN + 1800, Some(autumn), Some(AUTUMN - 1800)), None);
    }

    #[test]
    fn a_slot_is_due_from_its_time_on_its_weekdays_only_and_once() {
        let tue = day(2026, 11, 24);
        let at = utc(tue, 7, 30);
        assert_eq!(BRIEF.due(&Berlin, at - 60, None, None), None, "not yet");
        assert_eq!(BRIEF.due(&Berlin, at, None, None), Some((tue, at)));
        assert_eq!(BRIEF.due(&Berlin, at + 30, Some(tue), Some(at)), None, "never twice for one slot");
        assert_eq!(BRIEF.due(&Berlin, at + 30, Some(day(2026, 11, 23)), None), Some((tue, at)), "yesterday's ran: today's is its own");
        let sat = day(2026, 11, 28);
        assert_eq!(BRIEF.due(&Berlin, utc(sat, 7, 30), None, None), None, "weekdays only");
        let never = Schedule { minute: 510, days: Weekdays(0) };
        assert_eq!(never.due(&Berlin, at, None, None), None);
        assert_eq!(never.next(&Berlin, at, None, None), None);
    }

    #[test]
    fn a_missed_slot_is_caught_up_within_three_hours_unless_the_routine_ran_that_day() {
        let tue = day(2026, 11, 24);
        let at = utc(tue, 7, 30);
        // The Mac slept through 08:30 and woke at 10:15.
        assert_eq!(BRIEF.due(&Berlin, at + 105 * 60, None, None), Some((tue, at)), "caught up");
        assert_eq!(BRIEF.due(&Berlin, at + CATCH_UP, None, None), None, "too late: it waits for tomorrow");
        // Run by hand at 07:00 that day: on time it still runs, caught up it doesn't.
        let by_hand = at - 90 * 60;
        assert_eq!(BRIEF.due(&Berlin, at + 30, None, Some(by_hand)), Some((tue, at)));
        assert_eq!(BRIEF.due(&Berlin, at + 3600, None, Some(by_hand)), None);
        // Run by hand after its time: that counts as its run.
        assert_eq!(BRIEF.due(&Berlin, at + 60, None, Some(at + 10)), None);
        // Yesterday's run doesn't stop today's catch-up.
        assert_eq!(BRIEF.due(&Berlin, at + 3600, None, Some(at - DAY_SECS)), Some((tue, at)));
        // Only the latest slot is caught up: a late one just before midnight, on wake after it.
        let late = Schedule { minute: 23 * 60 + 30, days: Weekdays::EVERY_DAY };
        let wed = day(2026, 11, 25);
        let slot = utc(tue, 22, 30);
        assert_eq!(late.due(&Berlin, utc(wed, 0, 15), None, None), Some((tue, slot)), "yesterday's, past midnight");
        assert_eq!(late.due(&Berlin, utc(wed, 0, 15), Some(tue), Some(slot)), None);
    }

    #[test]
    fn a_last_slot_or_run_in_the_future_after_the_clock_went_back_doesnt_block_runs() {
        let tue = day(2026, 11, 24);
        let at = utc(tue, 7, 30);
        // The clock was a week ahead when it last ran, then set right.
        let ahead = Some(day(2026, 12, 1));
        assert_eq!(BRIEF.due(&Berlin, at, ahead, Some(at + 7 * DAY_SECS)), Some((tue, at)), "treated as unknown");
        assert_eq!(BRIEF.next(&Berlin, at - 3600, ahead, Some(at + 7 * DAY_SECS)), Some(at), "today's slot, not the one after the future day");
    }

    #[test]
    fn a_slot_that_failed_for_a_passing_reason_is_tried_twice_more_a_few_minutes_apart_within_catch_up() {
        let tue = day(2026, 11, 24);
        let at = utc(tue, 7, 30);
        let failed = |ran: i64| Some(ran);
        // The first try failed (no network on wake): again once RETRY_AFTER has passed.
        assert_eq!(BRIEF.retry(&Berlin, at + 60, Some(tue), 1, failed(at)), None, "not at once");
        assert_eq!(BRIEF.retry(&Berlin, at + RETRY_AFTER, Some(tue), 1, failed(at)), Some((tue, at)));
        assert_eq!(BRIEF.retry(&Berlin, at + 2 * RETRY_AFTER, Some(tue), 2, failed(at + RETRY_AFTER)), Some((tue, at)), "the second retry");
        assert_eq!(BRIEF.retry(&Berlin, at + 3 * RETRY_AFTER, Some(tue), 3, failed(at + 2 * RETRY_AFTER)), None, "two retries at most");
        // Never past the catch-up window, never for an earlier slot, never without a failed try.
        assert_eq!(BRIEF.retry(&Berlin, at + CATCH_UP, Some(tue), 1, failed(at + CATCH_UP - RETRY_AFTER)), None);
        assert_eq!(BRIEF.retry(&Berlin, at + RETRY_AFTER, Some(tue), 1, failed(at - DAY_SECS)), None, "yesterday's failure");
        assert_eq!(BRIEF.retry(&Berlin, at + RETRY_AFTER, Some(tue), 1, None), None, "it went well, or failed for good");
        assert_eq!(BRIEF.retry(&Berlin, at + RETRY_AFTER, Some(day(2026, 11, 23)), 1, failed(at)), None, "this slot wasn't tried");
        // Which failures pass: pi didn't start, the network, the guard's answer late; not the budget, the clock or the model.
        for passing in ["pi couldn't start: Resource temporarily unavailable", "Connection error.", "fetch failed", "getaddrinfo ENOTFOUND api.anthropic.com", "read ECONNRESET"] {
            assert!(super::super::run::transient(passing), "{passing}");
        }
        for lasting in ["overloaded", "The model refused.", "It spent 5 tokens, over its budget of 1, and was stopped.", "invalid x-api-key"] {
            assert!(!super::super::run::transient(lasting), "{lasting}");
        }
    }

    #[test]
    fn after_the_mac_wakes_catch_up_waits_for_the_network_to_settle() {
        let woke = 1_000_000;
        assert!(settling(Some(woke), woke));
        assert!(settling(Some(woke), woke + SETTLE - 1));
        assert!(!settling(Some(woke), woke + SETTLE));
        assert!(!settling(None, woke), "no wake: nothing to wait for");
        assert!(!settling(Some(woke + 3600), woke), "a wake in the future (the clock went back) holds nothing");
    }

    #[test]
    fn the_next_run_is_now_when_due_else_the_next_slot_on_its_weekdays() {
        let fri = day(2026, 11, 27);
        let at = utc(fri, 7, 30);
        assert_eq!(BRIEF.next(&Berlin, at - 3600, None, None), Some(at));
        assert_eq!(BRIEF.next(&Berlin, at + 60, None, None), Some(at + 60), "due: now");
        let mon = day(2026, 11, 30);
        assert_eq!(BRIEF.next(&Berlin, at + 60, Some(fri), Some(at)), Some(utc(mon, 7, 30)), "after the weekend");
    }
}
