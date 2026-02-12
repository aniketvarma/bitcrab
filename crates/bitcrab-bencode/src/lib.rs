pub use std::collections::HashMap;
use thiserror::Error;

/// All errors that can occur while parsing bencode data.
#[derive(Error, Debug)]
pub enum BencodeError {
    #[error("Unexpected end of data")]
    UnexpectedEnd,

    #[error("Invalid bencode format at position {0}")]
    InvalidFormat(usize),

    #[error("Missing '{0}' terminator")]
    MissingTerminator(String),

    #[error("Invalid UTF-8: {0}")]
    InvalidUtf8(String),

    #[error("Invalid integer")]
    InvalidInteger,

    #[error("Invalid or out-of-bounds string length")]
    InvalidStringLength,

    #[error("Dictionary key must be a valid UTF-8 string")]
    InvalidDictKey,

    #[error("Missing 'info' dictionary in torrent file")]
    MissingInfoDict,

    #[error("Torrent file must start with a dictionary")]
    InvalidStructure,
}

/// Represents a parsed bencode value — can be an integer, byte string, list, or dict.
#[derive(Debug, Clone, PartialEq)]
pub enum BencodeValue {
    Integer(i64),
    String(Vec<u8>),
    List(Vec<BencodeValue>),
    Dict(HashMap<String, BencodeValue>),
}

impl BencodeValue {
    /// Returns the inner integer if this value is an Integer, otherwise None.
    pub fn get_integer(&self) -> Option<i64> {
        if let BencodeValue::Integer(i) = self {
            Some(*i)
        } else {
            None
        }
    }

    /// Returns the inner bytes if this value is a String, otherwise None.
    pub fn get_string(&self) -> Option<&[u8]> {
        if let BencodeValue::String(s) = self {
            Some(s)
        } else {
            None
        }
    }

    /// Returns the inner slice if this value is a List, otherwise None.
    pub fn get_list(&self) -> Option<&[BencodeValue]> {
        if let BencodeValue::List(l) = self {
            Some(l)
        } else {
            None
        }
    }

    /// Returns the inner map if this value is a Dict, otherwise None.
    pub fn get_dict(&self) -> Option<&HashMap<String, BencodeValue>> {
        if let BencodeValue::Dict(d) = self {
            Some(d)
        } else {
            None
        }
    }
}

/// Entry point — parse a full bencode buffer starting from position 0.
pub fn parse_bencode(data: &[u8]) -> Result<BencodeValue, BencodeError> {
    let (value, _pos) = parse_bencode_recursive(data, 0)?;
    Ok(value)
}

/// Recursively parse a single bencode value starting at `pos`.
/// Returns the parsed value and the position after it.
pub fn parse_bencode_recursive(
    data: &[u8],
    pos: usize,
) -> Result<(BencodeValue, usize), BencodeError> {
    if pos >= data.len() {
        return Err(BencodeError::UnexpectedEnd);
    }

    // Check the first byte to decide what type comes next: i=integer, l=list, d=dict, digit=string.
    match data[pos] {
        b'i' => parse_integer(data, pos),
        b'l' => parse_list(data, pos),
        b'd' => parse_dict(data, pos),
        b'0'..=b'9' => parse_string(data, pos),
        _ => Err(BencodeError::InvalidFormat(pos)),
    }
}

/// Parse a bencode integer. Format: i<number>e
pub fn parse_integer(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), BencodeError> {
    pos += 1; // skip 'i'
    let e_pos = find_byte(data, b'e', pos)
        .ok_or_else(|| BencodeError::MissingTerminator("e".to_string()))?;
    let int_str = std::str::from_utf8(&data[pos..e_pos])
        .map_err(|e| BencodeError::InvalidUtf8(e.to_string()))?;

    let number = int_str
        .parse::<i64>()
        .map_err(|_| BencodeError::InvalidInteger)?;
    Ok((BencodeValue::Integer(number), e_pos + 1))
}

/// Parse a bencode string. Format: <length>:<bytes>
pub fn parse_string(data: &[u8], pos: usize) -> Result<(BencodeValue, usize), BencodeError> {
    // Find the colon separating the length from the content.
    let colon_pos = find_byte(data, b':', pos)
        .ok_or_else(|| BencodeError::MissingTerminator(":".to_string()))?;
    let len_str = std::str::from_utf8(&data[pos..colon_pos])
        .map_err(|e| BencodeError::InvalidUtf8(e.to_string()))?;
    let len = len_str
        .parse::<usize>()
        .map_err(|_| BencodeError::InvalidStringLength)?;
    let string_start = colon_pos + 1;
    let string_end = string_start + len;
    if string_end > data.len() {
        return Err(BencodeError::InvalidStringLength);
    }

    let string_bytes = &data[string_start..string_end];

    Ok((BencodeValue::String(string_bytes.to_vec()), string_end))
}

/// Parse a bencode list. Format: l<items>e
pub fn parse_list(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), BencodeError> {
    pos += 1; // skip 'l'

    let mut list: Vec<BencodeValue> = Vec::new();

    // Parse items until we hit 'e'.
    while data[pos] != b'e' {
        let (value, new_pos) = parse_bencode_recursive(data, pos)?;
        list.push(value);
        pos = new_pos;
    }

    Ok((BencodeValue::List(list), pos + 1))
}

/// Parse a bencode dictionary. Format: d<key><value>...e
/// Keys are always strings; values can be any bencode type.
pub fn parse_dict(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), BencodeError> {
    pos += 1; // skip 'd'
    let mut dict: HashMap<String, BencodeValue> = HashMap::new();

    while data[pos] != b'e' {
        // Keys are always bencode strings.
        let (key_value, new_pos) = parse_string(data, pos)?;
        let key = if let BencodeValue::String(v) = key_value {
            String::from_utf8(v).map_err(|_| BencodeError::InvalidDictKey)?
        } else {
            return Err(BencodeError::InvalidDictKey);
        };

        let (value, latest_pos) = parse_bencode_recursive(data, new_pos)?;
        dict.insert(key, value);
        pos = latest_pos;
    }

    Ok((BencodeValue::Dict(dict), pos + 1))
}

/// Find the first occurrence of `target` byte starting at `start`.
/// Returns the absolute position in `data`, or None if not found.
pub fn find_byte(data: &[u8], target: u8, start: usize) -> Option<usize> {
    let data = &data[start..];
    let byte_pos = data.iter().position(|&x| x == target);
    byte_pos.map(|p| p + start)
}

/// Extract the raw bytes of the `info` dictionary from a torrent file.
/// Used to compute the info hash (SHA1 of this slice).
pub fn extract_info_bytes(data: &[u8]) -> Result<Vec<u8>, BencodeError> {
    if data.is_empty() || data[0] != b'd' {
        return Err(BencodeError::InvalidStructure);
    }

    let mut pos = 1;

    while pos < data.len() && data[pos] != b'e' {
        let (key_value, new_pos) = parse_string(data, pos)?;
        let key = if let BencodeValue::String(v) = key_value {
            String::from_utf8(v).map_err(|_| BencodeError::InvalidDictKey)?
        } else {
            return Err(BencodeError::InvalidDictKey);
        };

        let value_start = new_pos;

        let (_, value_end) = parse_bencode_recursive(data, new_pos)?;

        if key == "info" {
            // Return the raw bytes of the info dict, not the parsed value.
            return Ok(data[value_start..value_end].to_vec());
        }

        pos = value_end;
    }

    Err(BencodeError::MissingInfoDict)
}

#[cfg(test)]
mod tests;
