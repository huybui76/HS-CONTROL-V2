use rosc::OscType;
use serde::{Deserialize, Serialize};

/// An OSC argument, limited to the types shows actually use. Unlike `rosc::OscType`
/// it can be saved in a project file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Arg {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(String),
    Bool(bool),
    Blob(Vec<u8>),
    Nil,
    /// Received an OSC type this app does not handle (array, color, MIDI, time...).
    /// It can never be sent.
    Unsupported,
}

impl Arg {
    /// The value as a float if it is numeric.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Arg::Int(v) => Some(*v as f32),
            Arg::Long(v) => Some(*v as f32),
            Arg::Float(v) => Some(*v),
            Arg::Double(v) => Some(*v as f32),
            _ => None,
        }
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Arg::Float(_) | Arg::Double(_))
    }

    /// False for NaN/infinite floats, which JSON cannot represent.
    pub fn is_finite(&self) -> bool {
        match self {
            Arg::Float(v) => v.is_finite(),
            Arg::Double(v) => v.is_finite(),
            _ => true,
        }
    }
}

impl From<&OscType> for Arg {
    fn from(value: &OscType) -> Self {
        match value {
            OscType::Int(v) => Arg::Int(*v),
            OscType::Long(v) => Arg::Long(*v),
            OscType::Float(v) => Arg::Float(*v),
            OscType::Double(v) => Arg::Double(*v),
            OscType::String(v) => Arg::Str(v.clone()),
            OscType::Bool(v) => Arg::Bool(*v),
            OscType::Blob(v) => Arg::Blob(v.clone()),
            OscType::Nil => Arg::Nil,
            _ => Arg::Unsupported,
        }
    }
}

/// `None` for [`Arg::Unsupported`].
pub(crate) fn to_osc(arg: &Arg) -> Option<OscType> {
    Some(match arg {
        Arg::Int(v) => OscType::Int(*v),
        Arg::Long(v) => OscType::Long(*v),
        Arg::Float(v) => OscType::Float(*v),
        Arg::Double(v) => OscType::Double(*v),
        Arg::Str(v) => OscType::String(v.clone()),
        Arg::Bool(v) => OscType::Bool(*v),
        Arg::Blob(v) => OscType::Blob(v.clone()),
        Arg::Nil => OscType::Nil,
        Arg::Unsupported => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_supported_types_both_ways() {
        let all = [
            Arg::Int(-3),
            Arg::Long(1 << 40),
            Arg::Float(0.5),
            Arg::Double(0.25),
            Arg::Str("x".into()),
            Arg::Bool(true),
            Arg::Blob(vec![1, 2]),
            Arg::Nil,
        ];
        for arg in all {
            let osc = to_osc(&arg).unwrap();
            assert_eq!(Arg::from(&osc), arg);
        }
    }

    #[test]
    fn unsupported_types_map_to_unsupported_and_cannot_be_sent() {
        for osc in [
            OscType::Inf,
            OscType::Char('a'),
            OscType::Array(rosc::OscArray { content: vec![] }),
        ] {
            assert_eq!(Arg::from(&osc), Arg::Unsupported);
        }
        assert_eq!(to_osc(&Arg::Unsupported), None);
    }

    #[test]
    fn numeric_helpers() {
        assert_eq!(Arg::Int(3).as_f32(), Some(3.0));
        assert_eq!(Arg::Long(4).as_f32(), Some(4.0));
        assert_eq!(Arg::Float(0.5).as_f32(), Some(0.5));
        assert_eq!(Arg::Double(0.25).as_f32(), Some(0.25));
        assert_eq!(Arg::Str("1".into()).as_f32(), None);
        assert!(Arg::Float(1.0).is_float());
        assert!(Arg::Double(1.0).is_float());
        assert!(!Arg::Int(1).is_float());
        assert!(Arg::Float(1.0).is_finite());
        assert!(!Arg::Float(f32::NAN).is_finite());
        assert!(!Arg::Double(f64::INFINITY).is_finite());
        assert!(Arg::Nil.is_finite());
    }

    #[test]
    fn serde_is_tagged() {
        let json = serde_json::to_value(Arg::Int(1)).unwrap();
        assert_eq!(json, serde_json::json!({ "type": "int", "value": 1 }));
        assert_eq!(
            serde_json::to_value(Arg::Nil).unwrap(),
            serde_json::json!({ "type": "nil" })
        );
        let back: Arg = serde_json::from_str(r#"{"type":"float","value":0.5}"#).unwrap();
        assert_eq!(back, Arg::Float(0.5));
    }
}
