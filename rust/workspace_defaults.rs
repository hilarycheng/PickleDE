//! Exact application IDs shared by the Settings editor and compositor.
pub const LIMIT: usize = 128;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id.trim() == id
        && !id.contains('*')
        && !id.chars().any(char::is_control)
}
