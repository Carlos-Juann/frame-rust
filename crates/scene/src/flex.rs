//! Tolerant `serde` deserializers for Wallpaper Engine JSON files (`scene.json`, `project.json`,
//! materials, effects, particles).
//!
//! Wallpaper Engine's editor, legacy versions, and community tools frequently serialize the same
//! logical field as different JSON types across wallpapers — e.g. a bare `f32` vs `"50.0"` vs
//! `"32.0 32.0"` vs `{"user": "...", "value": 50.0}`, `bool` vs `0`/`1` vs `{"value": true}`,
//! or `null` in place of an empty array. These helpers prevent single-field type drift from
//! failing the entire scene parse.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

fn unwrap_bound_value(val: &Value) -> &Value {
    match val {
        Value::Object(map) => map.get("value").unwrap_or(val),
        _ => val,
    }
}

/// Deserializes `Option<f32>` from a number, string (`"50"` or `"32 16"`), bound object
/// `{"value": ...}`, or `null` (falling back to `None` instead of failing).
pub fn opt_f32<'de, D>(deserializer: D) -> Result<Option<f32>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = raw else {
        return Ok(None);
    };
    let inner = unwrap_bound_value(&val);
    Ok(match inner {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s
            .split_whitespace()
            .next()
            .and_then(|first| first.parse::<f32>().ok()),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    })
}

/// Deserializes `Option<u32>` from an integer, float, string, bound object `{"value": ...}`, or `null`.
pub fn opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = raw else {
        return Ok(None);
    };
    let inner = unwrap_bound_value(&val);
    Ok(match inner {
        Value::Number(n) => n
            .as_u64()
            .and_then(|u| u32::try_from(u).ok())
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u32)),
        Value::String(s) => s
            .split_whitespace()
            .next()
            .and_then(|first| first.parse::<f64>().ok())
            .filter(|f| *f >= 0.0)
            .map(|f| f.round() as u32),
        _ => None,
    })
}

/// Deserializes `Option<i32>` from an integer, float, string, bound object `{"value": ...}`, or `null`.
pub fn opt_i32<'de, D>(deserializer: D) -> Result<Option<i32>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = raw else {
        return Ok(None);
    };
    let inner = unwrap_bound_value(&val);
    Ok(match inner {
        Value::Number(n) => n
            .as_i64()
            .and_then(|i| i32::try_from(i).ok())
            .or_else(|| n.as_f64().map(|f| f.round() as i32)),
        Value::String(s) => s
            .split_whitespace()
            .next()
            .and_then(|first| first.parse::<f64>().ok())
            .map(|f| f.round() as i32),
        _ => None,
    })
}

/// Deserializes `Option<bool>` from a bool, integer (`0`/`1`), `"true"`/`"false"`, bound object
/// `{"value": ...}`, or `null`.
pub fn opt_bool<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = raw else {
        return Ok(None);
    };
    let inner = unwrap_bound_value(&val);
    Ok(match inner {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|f| f != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" | "" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

/// Deserializes a `Vec<T>`, treating JSON `null` as an empty vector.
pub fn vec_or_null<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserializes a `Vec<String>` from an array of strings, a single string, or `null`.
pub fn vec_string_or_single<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    Ok(match val {
        Value::Array(arr) => arr
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Value::String(s) if !s.is_empty() => vec![s],
        _ => Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Sample {
        #[serde(default, deserialize_with = "opt_f32")]
        a: Option<f32>,
        #[serde(default, deserialize_with = "opt_bool")]
        b: Option<bool>,
        #[serde(default, deserialize_with = "opt_u32")]
        c: Option<u32>,
        #[serde(default, deserialize_with = "vec_string_or_single")]
        d: Vec<String>,
        #[serde(default, deserialize_with = "vec_or_null")]
        e: Vec<i32>,
    }

    #[test]
    fn tolerates_bound_objects_strings_and_null_arrays() {
        let s: Sample = serde_json::from_str(
            r#"{
                "a": {"user": "p", "value": "32.5 16.0"},
                "b": {"user": "flag", "value": 1},
                "c": "4.0",
                "d": "sounds/rain.mp3",
                "e": null
            }"#,
        )
        .unwrap();
        assert_eq!(s.a, Some(32.5));
        assert_eq!(s.b, Some(true));
        assert_eq!(s.c, Some(4));
        assert_eq!(s.d, vec!["sounds/rain.mp3"]);
        assert!(s.e.is_empty());
    }
}
