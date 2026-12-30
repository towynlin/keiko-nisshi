//! Today and now, for the PWA.

use jiff::Timestamp;
use jiff::civil::Date;
use keiko_core::sync::DojoRow;

pub fn now() -> Timestamp {
    Timestamp::from_millisecond(js_sys::Date::now() as i64).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// Today in the home dōjō's time zone, else in the browser's.
pub fn today(dojos: &[DojoRow]) -> Date {
    keiko_core::home_today(dojos, now()).unwrap_or_else(|| {
        let d = js_sys::Date::new_0();
        Date::new(
            d.get_full_year() as i16,
            (d.get_month() + 1) as i8,
            d.get_date() as i8,
        )
        .unwrap_or(Date::MIN)
    })
}

/// `28 Dec`, with the year unless it's this year's. Unparseable dates as they are.
pub fn short(local_date: &str, today: Date) -> String {
    local_date.parse::<Date>().map_or_else(
        |_| local_date.to_owned(),
        |d| {
            let format = if d.year() == today.year() {
                "%-d %b"
            } else {
                "%-d %b %Y"
            };
            d.strftime(format).to_string()
        },
    )
}
