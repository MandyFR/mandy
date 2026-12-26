//! What the actions say goes to this engine's log.

pub(crate) fn line(args: std::fmt::Arguments<'_>) {
    tracing::info!("{args}");
}

pub(crate) fn line_err(args: std::fmt::Arguments<'_>) {
    tracing::warn!("{args}");
}

macro_rules! say {
    ($($arg:tt)*) => {
        $crate::out::line(format_args!($($arg)*))
    };
}

macro_rules! say_err {
    ($($arg:tt)*) => {
        $crate::out::line_err(format_args!($($arg)*))
    };
}

pub(crate) use {say, say_err};
