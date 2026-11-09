use thiserror::Error;

/// Longest address we accept for sending.
pub const MAX_ADDRESS_LEN: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AddressError {
    #[error("address is empty")]
    Empty,
    #[error("address must start with '/'")]
    MissingSlash,
    #[error("address is longer than {MAX_ADDRESS_LEN} characters")]
    TooLong,
    #[error("address has an empty part (\"//\" or a trailing '/')")]
    EmptySegment,
    #[error("character {0:?} is not allowed in a concrete address")]
    BadChar(char),
}

/// Check an address we are about to *send*. Wildcard and pattern characters
/// (`* ? [ ] { } ,`) are reserved for receivers, `#` for bundles, and whitespace and
/// control characters never belong in an address.
pub fn validate_address(address: &str) -> Result<(), AddressError> {
    if address.is_empty() {
        return Err(AddressError::Empty);
    }
    if !address.starts_with('/') {
        return Err(AddressError::MissingSlash);
    }
    if address.len() > MAX_ADDRESS_LEN {
        return Err(AddressError::TooLong);
    }
    if let Some(bad) = address.chars().find(|c| !is_allowed(*c)) {
        return Err(AddressError::BadChar(bad));
    }
    // "/" alone, "//" and a trailing slash all leave an empty segment.
    if address[1..].split('/').any(str::is_empty) {
        return Err(AddressError::EmptySegment);
    }
    Ok(())
}

fn is_allowed(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '#' | '*' | ',' | '?' | '[' | ']' | '{' | '}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_real_resolume_addresses() {
        for ok in [
            "/composition/layers/1/clips/2/connect",
            "/composition/layers/2/video/opacity",
            "/composition/groups/3/columns/1/connect",
            "/a",
            "/a_b-c.d:e",
        ] {
            assert_eq!(validate_address(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn rejects_bad_addresses() {
        assert_eq!(validate_address(""), Err(AddressError::Empty));
        assert_eq!(
            validate_address("composition"),
            Err(AddressError::MissingSlash)
        );
        assert_eq!(validate_address("/"), Err(AddressError::EmptySegment));
        assert_eq!(validate_address("/a//b"), Err(AddressError::EmptySegment));
        assert_eq!(validate_address("/a/"), Err(AddressError::EmptySegment));
        assert_eq!(validate_address("/a b"), Err(AddressError::BadChar(' ')));
        assert_eq!(validate_address("/a*"), Err(AddressError::BadChar('*')));
        assert_eq!(validate_address("/a{b,c}"), Err(AddressError::BadChar('{')));
        assert_eq!(validate_address("/a#b"), Err(AddressError::BadChar('#')));
        assert_eq!(validate_address("/a?b"), Err(AddressError::BadChar('?')));
        assert_eq!(validate_address("/a[1]"), Err(AddressError::BadChar('[')));
        assert_eq!(validate_address("/a,b"), Err(AddressError::BadChar(',')));
        assert_eq!(
            validate_address("/\u{e9}"),
            Err(AddressError::BadChar('\u{e9}'))
        );
        assert_eq!(validate_address("/a\nb"), Err(AddressError::BadChar('\n')));
        assert_eq!(validate_address("/a\0"), Err(AddressError::BadChar('\0')));
    }

    #[test]
    fn length_limit() {
        let ok = format!("/{}", "a".repeat(MAX_ADDRESS_LEN - 1));
        assert_eq!(validate_address(&ok), Ok(()));
        assert_eq!(
            validate_address(&format!("{ok}a")),
            Err(AddressError::TooLong)
        );
    }

    #[test]
    fn messages_are_readable() {
        assert!(AddressError::BadChar('*').to_string().contains('*'));
        assert!(AddressError::TooLong.to_string().contains("256"));
    }
}
