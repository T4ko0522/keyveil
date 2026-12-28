#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pin {
    OpenPgpUser,
    OpenPgpAdmin,
    Fido2,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target<'a> {
    pub request: u64,
    pub key: &'a str,
    pub pin: Pin,
}

pub struct Counter<'a> {
    pub target: Target<'a>,
    /// True only when the source verified freshness for this input request.
    pub fresh: bool,
    pub remaining: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Attempts {
    #[default]
    Unknown,
    Remaining(u8),
    Warning,
    Last,
    Locked,
}

impl Attempts {
    pub(crate) fn resolve(sample: Option<(Target<'_>, Counter<'_>)>) -> Self {
        let Some((target, count)) = sample else {
            return Self::Unknown;
        };
        if !count.fresh || target.key.is_empty() || target != count.target {
            return Self::Unknown;
        }
        match count.remaining {
            0 => Self::Locked,
            1 => Self::Last,
            2 => Self::Warning,
            n => Self::Remaining(n),
        }
    }
}
