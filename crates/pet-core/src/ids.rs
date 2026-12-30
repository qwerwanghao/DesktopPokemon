use crate::AppError;
use serde::{Deserialize, Serialize};
use std::fmt;

// Deserialization goes through the same validation as the public constructor.
// Preserve nonblank values verbatim so distinct opaque keys never coalesce.
macro_rules! define_id {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, AppError> {
                Self::try_from(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = AppError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                if value.trim().is_empty() {
                    return Err(AppError::EmptyId {
                        kind: stringify!($name).into(),
                    });
                }
                Ok(Self(value))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

define_id!(PetId);
define_id!(ProviderId);
define_id!(RuleId);
define_id!(TaskId);
define_id!(IdempotencyKey);
