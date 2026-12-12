// Copyright (c) 2026 StayBlue
// SPDX-License-Identifier: MIT
// Modified for Zemer: taken from aac-decoder 0.0.3, keeping only the errors
// that the SBR and PS tools give.

//! Why SBR or PS data could not be decoded.

use std::fmt;

/// Why an SBR payload, or the PS data inside one, could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The data ended within the syntax it holds.
    Truncated,
    /// The data breaks the syntax or the semantics of the standard.
    Invalid(Invalid),
}

/// What makes data invalid. Its [`Display`](fmt::Display) names the field
/// or the rule that the data breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid(pub(crate) &'static str);

impl Error {
    pub(crate) fn invalid(what: &'static str) -> Self {
        Self::Invalid(Invalid(what))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the data ends within its syntax"),
            Self::Invalid(invalid) => write!(f, "invalid data: {invalid}"),
        }
    }
}

impl Invalid {
    /// The field or the rule that the data breaks.
    pub fn reason(&self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}
