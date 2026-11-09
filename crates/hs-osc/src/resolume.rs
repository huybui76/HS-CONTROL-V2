//! Resolume Arena OSC addresses.
//!
//! Every address here is built from a template that users can override in settings. The
//! ones seen on a real Resolume are marked [`Verified::Seen`]; the others are
//! [`Verified::Unverified`] and must be confirmed against Resolume before relying on them
//! (see `docs/resolume-osc.md`).

/// How sure we are that Resolume really uses an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verified {
    /// Observed in a capture from Resolume or in the Resolume documentation.
    Seen,
    /// Taken from memory of the Resolume OSC scheme. Check before shipping.
    Unverified,
}

/// `/composition/layers/{layer}/clips/{clip}/connect`
pub fn clip_connect(layer: u32, clip: u32) -> String {
    format!("/composition/layers/{layer}/clips/{clip}/connect")
}

/// `/composition/columns/{column}/connect`
pub fn column_connect(column: u32) -> String {
    format!("/composition/columns/{column}/connect")
}

/// `/composition/groups/{group}/columns/{column}/connect`
pub fn group_column_connect(group: u32, column: u32) -> String {
    format!("/composition/groups/{group}/columns/{column}/connect")
}

/// `/composition/layers/{layer}/video/opacity`
pub fn layer_opacity(layer: u32) -> String {
    format!("/composition/layers/{layer}/video/opacity")
}

pub const CLIP_CONNECT_STATUS: Verified = Verified::Seen;
pub const COLUMN_CONNECT_STATUS: Verified = Verified::Seen;
pub const LAYER_OPACITY_STATUS: Verified = Verified::Seen;
pub const GROUP_COLUMN_CONNECT_STATUS: Verified = Verified::Unverified;

/// Default template for the normalised (0..1) clip transport position, used by SMPTE
/// chase. `{layer}` and `{clip}` are replaced. **Unverified** against a real Resolume.
pub const DEFAULT_POSITION_TEMPLATE: &str =
    "/composition/layers/{layer}/clips/{clip}/transport/position";
pub const POSITION_STATUS: Verified = Verified::Unverified;

/// Which Resolume object a `.../connect` address triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectTarget {
    Clip { layer: u32, clip: u32 },
    Column { column: u32 },
    GroupColumn { group: u32, column: u32 },
}

/// Classify a connect address, or `None` if it is anything else. Strict: extra or missing
/// segments, zero indexes and non-numeric parts are all rejected.
pub fn parse_connect(address: &str) -> Option<ConnectTarget> {
    let parts: Vec<&str> = address.strip_prefix('/')?.split('/').collect();
    let num = |s: &str| s.parse::<u32>().ok().filter(|n| *n >= 1);
    match parts.as_slice() {
        ["composition", "layers", l, "clips", c, "connect"] => Some(ConnectTarget::Clip {
            layer: num(l)?,
            clip: num(c)?,
        }),
        ["composition", "columns", c, "connect"] => Some(ConnectTarget::Column { column: num(c)? }),
        ["composition", "groups", g, "columns", c, "connect"] => Some(ConnectTarget::GroupColumn {
            group: num(g)?,
            column: num(c)?,
        }),
        _ => None,
    }
}

/// Fill a position template for a clip. Returns `None` when the template does not contain
/// both placeholders (a typo would otherwise silently send to the wrong address).
pub fn position_address(template: &str, layer: u32, clip: u32) -> Option<String> {
    if !template.contains("{layer}") || !template.contains("{clip}") {
        return None;
    }
    let address = template
        .replace("{layer}", &layer.to_string())
        .replace("{clip}", &clip.to_string());
    crate::address::validate_address(&address)
        .ok()
        .map(|()| address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_match_the_resolume_scheme() {
        assert_eq!(clip_connect(1, 2), "/composition/layers/1/clips/2/connect");
        assert_eq!(column_connect(3), "/composition/columns/3/connect");
        assert_eq!(
            group_column_connect(2, 5),
            "/composition/groups/2/columns/5/connect"
        );
        assert_eq!(layer_opacity(2), "/composition/layers/2/video/opacity");
    }

    #[test]
    fn builders_produce_valid_send_addresses() {
        for a in [
            clip_connect(10, 20),
            column_connect(1),
            group_column_connect(1, 1),
            layer_opacity(9),
        ] {
            assert_eq!(crate::address::validate_address(&a), Ok(()), "{a}");
        }
    }

    #[test]
    fn parse_connect_roundtrips_the_builders() {
        assert_eq!(
            parse_connect(&clip_connect(1, 2)),
            Some(ConnectTarget::Clip { layer: 1, clip: 2 })
        );
        assert_eq!(
            parse_connect(&column_connect(7)),
            Some(ConnectTarget::Column { column: 7 })
        );
        assert_eq!(
            parse_connect(&group_column_connect(2, 3)),
            Some(ConnectTarget::GroupColumn {
                group: 2,
                column: 3
            })
        );
    }

    #[test]
    fn parse_connect_is_strict() {
        for bad in [
            "",
            "/",
            "composition/layers/1/clips/2/connect",
            "/composition/layers/0/clips/2/connect",
            "/composition/layers/1/clips/0/connect",
            "/composition/layers/x/clips/2/connect",
            "/composition/layers/-1/clips/2/connect",
            "/composition/layers/1/clips/2/connect/extra",
            "/composition/layers/1/clips/2",
            "/composition/layers/1/video/opacity",
            "/composition/columns/connect",
            "/composition/groups/1/columns/connect",
            "/composition/columns/0/connect",
            "/composition/groups/0/columns/1/connect",
            "/composition/groups/1/columns/0/connect",
            "/composition/layers/99999999999/clips/1/connect",
        ] {
            assert_eq!(parse_connect(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn position_template_is_filled_and_checked() {
        assert_eq!(
            position_address(DEFAULT_POSITION_TEMPLATE, 2, 4).as_deref(),
            Some("/composition/layers/2/clips/4/transport/position")
        );
        assert_eq!(position_address("/x/{layer}", 1, 1), None);
        assert_eq!(position_address("/x/{clip}", 1, 1), None);
        assert_eq!(position_address("/x/{layer}/{clip}/*", 1, 1), None);
        assert_eq!(position_address("x/{layer}/{clip}", 1, 1), None);
    }

    #[test]
    fn unverified_addresses_are_flagged() {
        assert_eq!(POSITION_STATUS, Verified::Unverified);
        assert_eq!(GROUP_COLUMN_CONNECT_STATUS, Verified::Unverified);
        assert_eq!(CLIP_CONNECT_STATUS, Verified::Seen);
        assert_eq!(COLUMN_CONNECT_STATUS, Verified::Seen);
        assert_eq!(LAYER_OPACITY_STATUS, Verified::Seen);
    }
}
