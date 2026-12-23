use std::borrow::Cow;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{Detail, Error};

/// Schema keyword marking a value that is bytes rather than JSON.
pub(crate) const BINARY: &str = "x-kiban-binary";

/// Bytes: a raw request or response body, or an uploaded file of a form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File {
    pub name: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

impl File {
    pub(crate) fn to_data_url(&self) -> String {
        let encode = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
        let mut url = format!(
            "data:{}",
            encode(self.content_type.as_deref().unwrap_or_default())
        );
        if let Some(name) = &self.name {
            url.push_str(";name=");
            url.push_str(&encode(name));
        }
        url.push_str(";base64,");
        STANDARD.encode_string(&self.data, &mut url);
        url
    }

    pub(crate) fn from_text(text: &str) -> Result<Self, base64::DecodeError> {
        let decode = |part: &str| percent_decode_str(part).decode_utf8_lossy().into_owned();
        let mut file = Self::default();
        let mut data = text;
        if let Some((meta, encoded)) = text
            .strip_prefix("data:")
            .and_then(|rest| rest.split_once(";base64,"))
        {
            let (content_type, name) = match meta.split_once(";name=") {
                Some((content_type, name)) => (content_type, Some(decode(name))),
                None => (meta, None),
            };
            file.content_type = Some(decode(content_type)).filter(|t| !t.is_empty());
            file.name = name;
            data = encoded;
        }
        file.data = STANDARD.decode(data)?;
        Ok(file)
    }
}

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_text(&text).map_err(D::Error::custom)
    }
}

impl JsonSchema for File {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "File".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "format": "binary", "x-kiban-binary": true })
    }
}

/// A field that may be left out but not be `null`. Use with `#[serde(default)]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Optional<T>(pub Option<T>);

impl<T> Default for Optional<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Optional<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(|value| Self(Some(value)))
    }
}

impl<T: JsonSchema> JsonSchema for Optional<T> {
    fn inline_schema() -> bool {
        T::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        T::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

/// A field that tells "not sent" from `null` from a value. Use with `#[serde(default)]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Nullable<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Nullable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::deserialize(deserializer).map(|value| value.map_or(Self::Null, Self::Value))
    }
}

impl<T: JsonSchema> JsonSchema for Nullable<T> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        <Option<T>>::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        <Option<T>>::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        <Option<T>>::json_schema(generator)
    }
}

fn default_limit() -> u32 {
    20
}

/// The query of a paginated list.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Page {
    /// Maximum number of items to return
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 100))]
    pub limit: u32,
    /// Opaque cursor from the previous page's next_cursor; omit for the first page
    #[serde(default)]
    pub cursor: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PageBody<T> {
    pub items: Vec<T>,
    /// Pass as cursor to get the next page; absent on the last page
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

pub fn encode_cursor<T: Serialize>(position: &T) -> Result<String, Error> {
    Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(position)?))
}

pub fn decode_cursor<T: DeserializeOwned>(cursor: &str) -> Result<T, Error> {
    URL_SAFE_NO_PAD
        .decode(cursor)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| {
            Error::invalid(vec![Detail::new(
                "cursor",
                "BASE_TYPE_INVALID",
                "Not a valid cursor.",
            )])
        })
}

/// Makes a page out of up to `limit + 1` rows: the extra one only tells that there is more.
pub fn paginate<T, C: Serialize>(
    mut rows: Vec<T>,
    limit: u32,
    cursor_of: impl Fn(&T) -> C,
) -> Result<PageBody<T>, Error> {
    let limit = (limit as usize).max(1);
    let mut next_cursor = None;
    if rows.len() > limit {
        rows.truncate(limit);
        next_cursor = Some(encode_cursor(&cursor_of(&rows[limit - 1]))?);
    }
    Ok(PageBody {
        items: rows,
        next_cursor,
    })
}
