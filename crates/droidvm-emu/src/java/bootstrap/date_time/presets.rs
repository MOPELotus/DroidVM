//! Android 16 DateTimeFormatter.java:742–1314, in static declaration order.
use super::plan::Part::{
    self, Append, CaseSensitive, ExtendedYear, Fraction, Instant, Literal, Number, Offset,
    Optional, Strict, Text, ZoneRegion,
};
const FOLD: Part = CaseSensitive(false);
const OFFSET: Part = Offset("+HH:MM:ss", "Z");
const DATE: &[Part] = &[
    ExtendedYear("Year"),
    Literal('-'),
    Number("MonthOfYear", 2),
    Literal('-'),
    Number("DayOfMonth", 2),
];
const TIME: &[Part] = &[
    Number("HourOfDay", 2),
    Literal(':'),
    Number("MinuteOfHour", 2),
    Optional(&[
        Literal(':'),
        Number("SecondOfMinute", 2),
        Optional(&[Fraction(0, 9, true)]),
    ]),
];
const LOCAL: &[Part] = &[FOLD, Append(DATE), Literal('T'), Append(TIME)];
const WITH_OFFSET: &[Part] = &[FOLD, Append(LOCAL), Strict(false), OFFSET, Strict(true)];
const REGION: Part = Optional(&[Literal('['), CaseSensitive(true), ZoneRegion, Literal(']')]);
const RFC: &[Part] = &[
    FOLD,
    Strict(false),
    Optional(&[Text("DayOfWeek"), Part::WeekdaySeparator]),
    Part::DayOfMonth,
    Literal(' '),
    Text("MonthOfYear"),
    Literal(' '),
    Number("Year", 4),
    Literal(' '),
    Number("HourOfDay", 2),
    Literal(':'),
    Number("MinuteOfHour", 2),
    Optional(&[Literal(':'), Number("SecondOfMinute", 2)]),
    Literal(' '),
    Offset("+HHMM", "GMT"),
];

pub(super) const PRESETS: &[(&str, &[Part])] = &[
    ("ISO_LOCAL_DATE", DATE),
    ("ISO_OFFSET_DATE", &[FOLD, Append(DATE), OFFSET]),
    ("ISO_DATE", &[FOLD, Append(DATE), Optional(&[OFFSET])]),
    ("ISO_LOCAL_TIME", TIME),
    ("ISO_OFFSET_TIME", &[FOLD, Append(TIME), OFFSET]),
    ("ISO_TIME", &[FOLD, Append(TIME), Optional(&[OFFSET])]),
    ("ISO_LOCAL_DATE_TIME", LOCAL),
    ("ISO_OFFSET_DATE_TIME", WITH_OFFSET),
    ("ISO_ZONED_DATE_TIME", &[Append(WITH_OFFSET), REGION]),
    (
        "ISO_DATE_TIME",
        &[Append(LOCAL), Optional(&[OFFSET, REGION])],
    ),
    (
        "ISO_ORDINAL_DATE",
        &[
            FOLD,
            ExtendedYear("Year"),
            Literal('-'),
            Number("DayOfYear", 3),
            Optional(&[OFFSET]),
        ],
    ),
    (
        "ISO_WEEK_DATE",
        &[
            FOLD,
            ExtendedYear("WeekBasedYear"),
            Part::WeekPrefix,
            Number("WeekOfWeekBasedYear", 2),
            Literal('-'),
            Number("DayOfWeek", 1),
            Optional(&[OFFSET]),
        ],
    ),
    ("ISO_INSTANT", &[FOLD, Instant]),
    (
        "BASIC_ISO_DATE",
        &[
            FOLD,
            Number("Year", 4),
            Number("MonthOfYear", 2),
            Number("DayOfMonth", 2),
            Optional(&[Strict(false), Offset("+HHMMss", "Z"), Strict(true)]),
        ],
    ),
    ("RFC_1123_DATE_TIME", RFC),
];
