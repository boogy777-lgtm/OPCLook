//! Platform-independent mapping between owned OPC Classic values and OPCLook.
#![cfg_attr(not(windows), allow(dead_code))]
use super::model::{BackendMsg, DataValue, Quality, Value, ValueOrigin, ValueTimes, VarType};
use opc_classic_types::Value as Classic;

pub(super) fn da_range(value: &Value, ty: &str) -> BackendMsg {
    BackendMsg::WriteOutOfRange {
        value: value.to_string(),
        ty: ty.to_string(),
    }
}

pub(super) fn convert_int(value: &Value) -> Result<i64, BackendMsg> {
    match value {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::I64(v) => Ok(*v),
        Value::U64(v) => i64::try_from(*v).map_err(|_| da_range(value, "I8")),
        Value::F64(v)
            if v.is_finite()
                && v.fract() == 0.0
                && *v >= -9_223_372_036_854_775_808.0
                && *v < 9_223_372_036_854_775_808.0 =>
        {
            Ok(*v as i64)
        }
        Value::Str(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| BackendMsg::DaNotInteger { value: s.clone() }),
        Value::DateTime(dt) => Ok(dt.timestamp()),
        _ => Err(BackendMsg::DaNotIntegerAny),
    }
}

pub(super) fn convert_uint(value: &Value) -> Result<u64, BackendMsg> {
    match value {
        Value::Bool(b) => Ok(u64::from(*b)),
        Value::I64(v) => u64::try_from(*v).map_err(|_| BackendMsg::DaNegativeValue {
            value: v.to_string(),
        }),
        Value::U64(v) => Ok(*v),
        Value::F64(v)
            if v.is_finite()
                && v.fract() == 0.0
                && *v >= 0.0
                && *v < 18_446_744_073_709_551_616.0 =>
        {
            Ok(*v as u64)
        }
        Value::Str(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| BackendMsg::DaNotUnsigned { value: s.clone() }),
        _ => Err(BackendMsg::DaNotUnsignedAny),
    }
}

pub(super) fn convert_float(value: &Value) -> Result<f64, BackendMsg> {
    value.as_f64().ok_or(BackendMsg::DaNotNumberAny)
}

pub(super) fn decode(value: Classic) -> Result<Value, BackendMsg> {
    Ok(match value {
        Classic::Empty => Value::Empty,
        Classic::Null => Value::Other("NULL".into()),
        Classic::Bool(v) => Value::Bool(v),
        Classic::I8(v) => Value::I64(v.into()),
        Classic::I16(v) => Value::I64(v.into()),
        Classic::I32(v) => Value::I64(v.into()),
        Classic::I64(v) => Value::I64(v),
        Classic::U8(v) => Value::U64(v.into()),
        Classic::U16(v) => Value::U64(v.into()),
        Classic::U32(v) => Value::U64(v.into()),
        Classic::U64(v) => Value::U64(v),
        Classic::F32(v) => Value::F64(v.into()),
        Classic::F64(v) => Value::F64(v),
        Classic::Currency(v) => Value::F64(v as f64 / 10_000.0),
        Classic::String(v) => Value::Str(v),
        Classic::Date(date) => {
            Value::DateTime(super::ole_time::from_ole_date(date).ok_or(BackendMsg::DaBadDate)?)
        }
        Classic::Error(code) => Value::Other(format!("HRESULT 0x{:08X}", code.raw())),
        Classic::Bytes(bytes) => Value::Bytes(bytes),
        Classic::Array(values) => {
            Value::Array(values.into_iter().map(decode).collect::<Result<_, _>>()?)
        }
        _ => return Err(BackendMsg::DaReadPayloadInvalid),
    })
}

pub(super) fn sample(value: Classic, quality: u16, ticks: u64, origin: ValueOrigin) -> DataValue {
    let timestamp = super::filetime::ticks_to_utc(ticks);
    let times = ValueTimes::da(timestamp, chrono::Utc::now(), origin);
    let vartype = match &value {
        Classic::Date(_) => Some(VarType::DATE.0),
        _ => None,
    };
    match decode(value) {
        Ok(value) => DataValue {
            value,
            quality: Quality::from_da(quality),
            timestamp,
            times,
            reason: None,
        },
        Err(cause) => DataValue {
            timestamp,
            times,
            ..DataValue::bad(BackendMsg::DaReadFailure {
                adapter: None,
                service: None,
                item: None,
                quality: Some(quality),
                filetime: Some(ticks),
                vartype,
                cause: Some(Box::new(cause)),
            })
        },
    }
}

pub(super) fn encode(value: &Value, hint: VarType) -> Result<Classic, BackendMsg> {
    use VarType as T;
    let range = || da_range(value, super::vt::vt_name(hint));
    Ok(match hint {
        T::EMPTY | T::VARIANT => match value {
            Value::Empty => Classic::Empty,
            Value::Bool(v) => Classic::Bool(*v),
            Value::I64(v) => i32::try_from(*v).map_or(Classic::I64(*v), Classic::I32),
            Value::U64(v) => Classic::U64(*v),
            Value::F64(v) if v.is_finite() => Classic::F64(*v),
            Value::DateTime(_) => return encode(value, T::DATE),
            Value::Str(_) => return encode(value, T::BSTR),
            _ => return Err(BackendMsg::DaVtUnsupported { vt: hint.0 }),
        },
        T::BOOL => Classic::Bool(match value {
            Value::Bool(v) => *v,
            Value::I64(v) => *v != 0,
            Value::U64(v) => *v != 0,
            Value::F64(v) if v.is_finite() => *v != 0.0,
            Value::Str(v) => match v.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "да" => true,
                "false" | "0" | "нет" => false,
                _ => return Err(range()),
            },
            _ => return Err(range()),
        }),
        T::I1 => Classic::I8(i8::try_from(convert_int(value)?).map_err(|_| range())?),
        T::I2 => Classic::I16(i16::try_from(convert_int(value)?).map_err(|_| range())?),
        T::I4 | T::INT => Classic::I32(i32::try_from(convert_int(value)?).map_err(|_| range())?),
        T::I8 => Classic::I64(convert_int(value)?),
        T::UI1 => Classic::U8(u8::try_from(convert_uint(value)?).map_err(|_| range())?),
        T::UI2 => Classic::U16(u16::try_from(convert_uint(value)?).map_err(|_| range())?),
        T::UI4 | T::UINT => Classic::U32(u32::try_from(convert_uint(value)?).map_err(|_| range())?),
        T::UI8 => Classic::U64(convert_uint(value)?),
        T::R4 | T::R8 => {
            let v = convert_float(value)?;
            if !v.is_finite() || (hint == T::R4 && v.abs() > f64::from(f32::MAX)) {
                return Err(range());
            }
            if hint == T::R4 {
                Classic::F32(v as f32)
            } else {
                Classic::F64(v)
            }
        }
        T::CY => {
            let scaled = (convert_float(value)? * 10_000.0).round();
            Classic::Currency(convert_int(&Value::F64(scaled)).map_err(|_| range())?)
        }
        T::DATE => {
            let Value::DateTime(date) = value else {
                return Err(BackendMsg::DaDateRequired);
            };
            Classic::Date(super::ole_time::to_ole_date(date).ok_or(BackendMsg::DaBadDate)?)
        }
        T::BSTR => Classic::String(match value {
            Value::Str(text) => text.clone(),
            Value::Bool(_) | Value::I64(_) | Value::U64(_) | Value::F64(_) | Value::DateTime(_) => {
                value.to_string()
            }
            _ => return Err(range()),
        }),
        _ => return Err(BackendMsg::DaVtUnsupported { vt: hint.0 }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_numeric_input_retains_typed_diagnostics() {
        assert!(matches!(
            convert_int(&Value::Str("bad".into())),
            Err(BackendMsg::DaNotInteger { .. })
        ));
        assert!(matches!(
            convert_int(&Value::Empty),
            Err(BackendMsg::DaNotIntegerAny)
        ));
        assert!(matches!(
            convert_uint(&Value::Str("-1".into())),
            Err(BackendMsg::DaNotUnsigned { .. })
        ));
        assert!(matches!(
            convert_uint(&Value::I64(-1)),
            Err(BackendMsg::DaNegativeValue { .. })
        ));
        assert!(matches!(
            convert_float(&Value::Empty),
            Err(BackendMsg::DaNotNumberAny)
        ));
    }

    #[test]
    fn wide_integer_and_float_boundaries_are_not_lossy() {
        assert_eq!(convert_int(&Value::I64(i64::MIN)).unwrap(), i64::MIN);
        assert_eq!(convert_uint(&Value::U64(u64::MAX)).unwrap(), u64::MAX);
        assert!(convert_int(&Value::U64(u64::MAX)).is_err());
        assert!(convert_int(&Value::F64(9_223_372_036_854_775_808.0)).is_err());
        assert!(convert_uint(&Value::F64(18_446_744_073_709_551_616.0)).is_err());
        assert!(convert_int(&Value::F64(1.25)).is_err());
        assert!(convert_uint(&Value::F64(f64::NAN)).is_err());
    }

    #[test]
    fn native_sample_retains_quality_and_filetime_independently_of_value() {
        let ticks = 116_444_736_000_000_001;
        let v = sample(Classic::U64(u64::MAX), 0xC0C0, ticks, ValueOrigin::Read);
        assert_eq!(v.value, Value::U64(u64::MAX));
        assert_eq!(v.quality, Quality::from_da(0xC0C0));
        assert_eq!(v.timestamp.unwrap().timestamp_nanos_opt(), Some(100));
        assert!(
            sample(Classic::Empty, 0, 0, ValueOrigin::Read)
                .timestamp
                .is_none()
        );
        let invalid = sample(
            Classic::Date(f64::NAN),
            0xC0,
            ticks,
            ValueOrigin::Subscription,
        );
        assert!(
            matches!(invalid.reason,Some(BackendMsg::DaReadFailure {quality:Some(0xc0),filetime:Some(t),..}) if t==ticks)
        );
    }
    #[test]
    fn writes_check_type_range_and_boolean_text_before_dispatch() {
        assert_eq!(
            encode(&Value::U64(u64::MAX), VarType::UI8).unwrap(),
            Classic::U64(u64::MAX)
        );
        assert!(encode(&Value::U64(256), VarType::UI1).is_err());
        assert!(encode(&Value::Str("invalid".into()), VarType::BOOL).is_err());
        assert!(encode(&Value::Array(vec![]), VarType(0x2003)).is_err());
        assert_eq!(
            encode(&Value::Str("Тест".into()), VarType::BSTR).unwrap(),
            Classic::String("Тест".into())
        );
    }
}
