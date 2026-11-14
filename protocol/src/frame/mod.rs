mod structs;

pub use self::{
    generation::{Discard, gen_frame, method_struct_frame_len, serialized_len},
    parsing::{frame_len, parse_frame},
    structs::*,
};

pub use crate::types::{
    generation::{
        BackToTheBuffer, GenError, GenResult, INVALID_FRAME, INVALID_LENGTH, INVALID_VALUE,
        NESTING_TOO_DEEP, SerializeFn,
    },
    parsing::{ParserError, ParserResult},
};
pub use cookie_factory::WriteContext;

/// Serialization utils
pub mod generation;
/// Parsing utils
pub mod parsing;
