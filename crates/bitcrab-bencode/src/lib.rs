//! # BitCrab Bencode
//!
//! A bencode parser for the BitTorrent protocol.
//!
//! Bencode is the encoding used by the BitTorrent protocol for storing and
//! transmitting loosely structured data. It supports four data types:
//! - Integers
//! - Byte strings
//! - Lists
//! - Dictionaries
//!
//! # Example
//!
//! ```
//! use bitcrab_bencode::parse_bencode;
//!
//! let data = b"d3:fooi42ee";
//! let value = parse_bencode(data).unwrap();
//! ```

pub use std::collections::HashMap;

/// Represents a bencode value.
///
/// Bencode supports four data types which map to Rust types as follows:
/// - `Integer(i64)` - A signed 64-bit integer
/// - `String(Vec<u8>)` - A byte string (not necessarily valid UTF-8)
/// - `List(Vec<BencodeValue>)` - An ordered list of values
/// - `Dict(HashMap<String, BencodeValue>)` - A dictionary with string keys
#[derive(Debug, Clone, PartialEq)]
pub enum BencodeValue {
    /// A signed 64-bit integer.
    Integer(i64),
    /// A byte string (raw bytes, not necessarily valid UTF-8).
    String(Vec<u8>),
    /// An ordered list of bencode values.
    List(Vec<BencodeValue>),
    /// A dictionary mapping string keys to bencode values.
    Dict(HashMap<String, BencodeValue>),
}

impl BencodeValue {
    /// Returns the integer value if this is an `Integer` variant.
    ///
    /// # Returns
    /// - `Some(i64)` if this is an integer
    /// - `None` otherwise
    pub fn get_integer(&self) -> Option<i64> {
        if let BencodeValue::Integer(i) = self {
            Some(*i)
        } else {
            None
        }
    }

    /// Returns a reference to the byte string if this is a `String` variant.
    ///
    /// # Returns
    /// - `Some(&[u8])` if this is a string
    /// - `None` otherwise
    pub fn get_string(&self) -> Option<&[u8]> {
        if let BencodeValue::String(s) = self {
            Some(s)
        } else {
            None
        }
    }

    /// Returns a reference to the list if this is a `List` variant.
    ///
    /// # Returns
    /// - `Some(&[BencodeValue])` if this is a list
    /// - `None` otherwise
    pub fn get_list(&self) -> Option<&[BencodeValue]> {
        if let BencodeValue::List(l) = self {
            Some(l)
        } else {
            None
        }
    }

    /// Returns a reference to the dictionary if this is a `Dict` variant.
    ///
    /// # Returns
    /// - `Some(&HashMap<String, BencodeValue>)` if this is a dictionary
    /// - `None` otherwise
    pub fn get_dict(&self) -> Option<&HashMap<String, BencodeValue>> {
        if let BencodeValue::Dict(d) = self {
            Some(d)
        } else {
            None
        }
    }
}

/// Parses bencode data and returns the parsed value.
///
/// This is the main entry point for parsing bencode data.
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
///
/// # Returns
/// * `Ok(BencodeValue)` - The parsed bencode value
/// * `Err(String)` - An error message if parsing fails
///
/// # Example
/// ```
/// use bitcrab_bencode::parse_bencode;
///
/// let value = parse_bencode(b"i42e").unwrap();
/// assert_eq!(value.get_integer(), Some(42));
/// ```
pub fn parse_bencode(data: &[u8]) -> Result<BencodeValue, String> {
    let (value, _pos) = parse_bencode_recursive(data, 0)?;
    Ok(value)
}

/// Recursively parses bencode data starting at a given position.
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
/// * `pos` - The position to start parsing from
///
/// # Returns
/// * `Ok((BencodeValue, usize))` - The parsed value and the position after parsing
/// * `Err(String)` - An error message if parsing fails
pub fn parse_bencode_recursive(data: &[u8], pos: usize) -> Result<(BencodeValue, usize), String> {
    if pos >= data.len() {
        return Err("Unexpected end of data".to_string());
    }

    match data[pos] {
        b'i' => parse_integer(data, pos),
        b'l' => parse_list(data, pos),
        b'd' => parse_dict(data, pos),
        b'0'..=b'9' => parse_string(data, pos),
        _ => Err(format!("Invalid bencode format at position {}", pos)),
    }
}

/// Parses a bencode integer starting at the given position.
///
/// Format: `i<number>e` (e.g., `i42e` for 42, `i-3e` for -3)
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
/// * `pos` - The position of the 'i' character
///
/// # Returns
/// * `Ok((BencodeValue::Integer, usize))` - The parsed integer and position after 'e'
/// * `Err(String)` - An error message if parsing fails
pub fn parse_integer(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), String> {
    pos += 1; // skip 'i'
    let e_pos = find_byte(data, b'e', pos).ok_or_else(|| "Missing 'e' for integer".to_string())?;
    let int_str = std::str::from_utf8(&data[pos..e_pos])
        .map_err(|_| "Invalid UTF-8 in integer".to_string())?;

    let number = int_str
        .parse::<i64>()
        .map_err(|_| "Invalid integer format".to_string())?;
    Ok((BencodeValue::Integer(number), e_pos + 1))
}

/// Parses a bencode string starting at the given position.
///
/// Format: `<length>:<contents>` (e.g., `4:spam` for "spam")
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
/// * `pos` - The position of the first digit of the length
///
/// # Returns
/// * `Ok((BencodeValue::String, usize))` - The parsed string and position after it
/// * `Err(String)` - An error message if parsing fails
pub fn parse_string(data: &[u8], pos: usize) -> Result<(BencodeValue, usize), String> {
    let colon_pos =
        find_byte(data, b':', pos).ok_or_else(|| "Missing ':' for string".to_string())?;
    let len_str = std::str::from_utf8(&data[pos..colon_pos])
        .map_err(|e| format!("Invalid String length:{}", e))?;
    let len = len_str
        .parse::<usize>()
        .map_err(|_| "Invalid string length".to_string())?;
    let string_start = colon_pos + 1;
    let string_end = string_start + len;
    if string_end > data.len() {
        return Err("String length exceeds data length".to_string());
    }

    let string_bytes = &data[string_start..string_end];

    Ok((BencodeValue::String(string_bytes.to_vec()), string_end))
}

/// Parses a bencode list starting at the given position.
///
/// Format: `l<contents>e` (e.g., `li1ei2ee` for [1, 2])
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
/// * `pos` - The position of the 'l' character
///
/// # Returns
/// * `Ok((BencodeValue::List, usize))` - The parsed list and position after 'e'
/// * `Err(String)` - An error message if parsing fails
pub fn parse_list(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), String> {
    pos += 1; // skip 'l'

    let mut list: Vec<BencodeValue> = Vec::new();

    while data[pos] != b'e' {
        let (value, new_pos) = parse_bencode_recursive(data, pos)?;
        list.push(value);
        pos = new_pos;
    }

    Ok((BencodeValue::List(list), pos + 1))
}

/// Parses a bencode dictionary starting at the given position.
///
/// Format: `d<key><value>...e` (e.g., `d3:fooi42ee` for {"foo": 42})
/// Keys must be strings and appear in sorted order.
///
/// # Arguments
/// * `data` - A byte slice containing the bencode data
/// * `pos` - The position of the 'd' character
///
/// # Returns
/// * `Ok((BencodeValue::Dict, usize))` - The parsed dictionary and position after 'e'
/// * `Err(String)` - An error message if parsing fails
pub fn parse_dict(data: &[u8], mut pos: usize) -> Result<(BencodeValue, usize), String> {
    pos += 1; // skip 'd'
    let mut dict: HashMap<String, BencodeValue> = HashMap::new();

    while data[pos] != b'e' {
        let key: String;
        let value: BencodeValue;
        let (key_value, new_pos) = parse_string(data, pos)?;
        if let BencodeValue::String(v) = key_value {
            key = String::from_utf8(v)
                .map_err(|_| "Dict key must be a valid utf-8 string".to_string())?;
        } else {
            return Err("Dictionary key must be string".to_string());
        }

        let (val, latest_pos) = parse_bencode_recursive(data, new_pos)?;
        value = val;
        dict.insert(key, value);
        pos = latest_pos;
    }

    Ok((BencodeValue::Dict(dict), pos + 1))
}

/// Finds the position of a target byte in the data starting from a given position.
///
/// # Arguments
/// * `data` - The byte slice to search in
/// * `target` - The byte to find
/// * `start` - The position to start searching from
///
/// # Returns
/// * `Some(usize)` - The absolute position of the target byte
/// * `None` - If the target byte is not found
pub fn find_byte(data: &[u8], target: u8, start: usize) -> Option<usize> {
    let data = &data[start..];
    let byte_pos = data.iter().position(|&x| x == target);
    byte_pos.map(|p| p + start)
}

/// Extracts the raw bytes of the "info" dictionary from a torrent file.
///
/// This is needed for computing the info hash (SHA1 of the info dictionary bytes).
/// The function parses the top-level dictionary and captures the raw bytes
/// when it encounters the "info" key.
///
/// # Arguments
/// * `data` - The raw bytes of the torrent file
///
/// # Returns
/// * `Ok(Vec<u8>)` - The raw bytes of the info dictionary (including 'd' and 'e')
/// * `Err(String)` - If parsing fails or info dictionary is not found
///
/// # Example
/// ```
/// use bitcrab_bencode::extract_info_bytes;
///
/// let torrent_data = b"d4:infod4:name4:test12:piece lengthi16384eee";
/// let info_bytes = extract_info_bytes(torrent_data).unwrap();
/// // info_bytes contains: b"d4:name4:test12:piece lengthi16384ee"
/// ```
pub fn extract_info_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.is_empty() || data[0] != b'd' {
        return Err("Torrent file must start with a dictionary".to_string());
    }

    let mut pos = 1; // skip 'd'

    while pos < data.len() && data[pos] != b'e' {
        // Parse key
        let (key_value, new_pos) = parse_string(data, pos)?;
        let key = if let BencodeValue::String(v) = key_value {
            String::from_utf8(v).map_err(|_| "Dict key must be a valid utf-8 string".to_string())?
        } else {
            return Err("Dictionary key must be string".to_string());
        };

        // Save start position of value
        let value_start = new_pos;

        // Parse value to find its end position
        let (_, value_end) = parse_bencode_recursive(data, new_pos)?;

        // If this is the "info" key, return raw bytes
        if key == "info" {
            return Ok(data[value_start..value_end].to_vec());
        }

        pos = value_end;
    }

    Err("Missing 'info' dictionary in torrent file".to_string())
}

#[cfg(test)]

mod tests {

    use super::*;

    #[test]

    fn test_parse_integer() {
        let data = b"i123e";
        let (value, pos) = parse_integer(data, 0).unwrap();
        assert_eq!(value, BencodeValue::Integer(123));
        assert_eq!(pos, 5);
    }

    #[test]
    fn test_parse_string() {
        let data = b"4:spam";
        let (value, pos) = parse_string(data, 0).unwrap();
        assert_eq!(value, BencodeValue::String(b"spam".to_vec()));
        assert_eq!(pos, 6);
    }

    #[test]

    fn test_parsing_list() {
        let data = b"lli24eee";
        let (value, pos) = parse_list(data, 0).unwrap();
        assert_eq!(pos, data.len());
        assert_eq!(
            value,
            BencodeValue::List(vec![BencodeValue::List(vec![BencodeValue::Integer(24)])])
        );
    }

    #[test]
    fn test_parsing_dict() {
        let data = b"d3:cati42e4:spam4:eggse";
        let (value, pos) = parse_dict(data, 0).unwrap();
        assert_eq!(pos, data.len());
        let mut expected_dict = HashMap::new();
        expected_dict.insert("cat".to_string(), BencodeValue::Integer(42));
        expected_dict.insert("spam".to_string(), BencodeValue::String(b"eggs".to_vec()));
        assert_eq!(value, BencodeValue::Dict(expected_dict));
    }

    #[test]
    fn test_parse_negative_integer() {
        let data = b"i-456e";
        let (value, pos) = parse_integer(data, 0).unwrap();
        assert_eq!(value, BencodeValue::Integer(-456));
        assert_eq!(pos, 6);
    }

    #[test]
    fn test_parse_zero() {
        let data = b"i0e";
        let (value, pos) = parse_integer(data, 0).unwrap();
        assert_eq!(value, BencodeValue::Integer(0));
        assert_eq!(pos, 3);
    }

    #[test]
    fn test_parse_empty_string() {
        let data = b"0:";
        let (value, pos) = parse_string(data, 0).unwrap();
        assert_eq!(value, BencodeValue::String(b"".to_vec()));
        assert_eq!(pos, 2);
    }

    #[test]
    fn test_parse_empty_list() {
        let data = b"le";
        let (value, pos) = parse_list(data, 0).unwrap();
        assert_eq!(value, BencodeValue::List(vec![]));
        assert_eq!(pos, 2);
    }

    #[test]
    fn test_parse_empty_dict() {
        let data = b"de";
        let (value, pos) = parse_dict(data, 0).unwrap();
        assert_eq!(value, BencodeValue::Dict(HashMap::new()));
        assert_eq!(pos, 2);
    }

    #[test]
    fn test_parse_nested_structures() {
        let data = b"d4:listli1ei2ee4:dictd3:key5:valuee3:str4:teste";
        let (value, pos) = parse_dict(data, 0).unwrap();
        assert_eq!(pos, data.len());

        let mut inner_dict = HashMap::new();
        inner_dict.insert("key".to_string(), BencodeValue::String(b"value".to_vec()));

        let mut expected_dict = HashMap::new();
        expected_dict.insert(
            "list".to_string(),
            BencodeValue::List(vec![BencodeValue::Integer(1), BencodeValue::Integer(2)]),
        );
        expected_dict.insert("dict".to_string(), BencodeValue::Dict(inner_dict));
        expected_dict.insert("str".to_string(), BencodeValue::String(b"test".to_vec()));

        assert_eq!(value, BencodeValue::Dict(expected_dict));
    }

    #[test]
    fn test_parse_bencode_recursive_integer() {
        let data = b"i789e";
        let (value, pos) = parse_bencode_recursive(data, 0).unwrap();
        assert_eq!(value, BencodeValue::Integer(789));
        assert_eq!(pos, 5);
    }

    #[test]
    fn test_parse_bencode_recursive_string() {
        let data = b"6:foobar";
        let (value, pos) = parse_bencode_recursive(data, 0).unwrap();
        assert_eq!(value, BencodeValue::String(b"foobar".to_vec()));
        assert_eq!(pos, 8);
    }

    #[test]
    fn test_parse_bencode_recursive_list() {
        let data = b"l4:spam4:eggse";
        let (value, pos) = parse_bencode_recursive(data, 0).unwrap();
        assert_eq!(
            value,
            BencodeValue::List(vec![
                BencodeValue::String(b"spam".to_vec()),
                BencodeValue::String(b"eggs".to_vec())
            ])
        );
        assert_eq!(pos, data.len());
    }

    #[test]
    fn test_parse_bencode_recursive_dict() {
        let data = b"d3:bar4:spam3:fooi42ee";
        let (value, pos) = parse_bencode_recursive(data, 0).unwrap();

        let mut expected_dict = HashMap::new();
        expected_dict.insert("bar".to_string(), BencodeValue::String(b"spam".to_vec()));
        expected_dict.insert("foo".to_string(), BencodeValue::Integer(42));

        assert_eq!(value, BencodeValue::Dict(expected_dict));
        assert_eq!(pos, data.len());
    }

    #[test]
    fn test_invalid_integer_missing_e() {
        let data = b"i123";
        let result = parse_integer(data, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_string_missing_colon() {
        let data = b"4spam";
        let result = parse_string(data, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_invalid_string_length_exceeds() {
        let data = b"10:short";
        let result = parse_string(data, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_find_byte() {
        let data = b"hello:world";
        assert_eq!(find_byte(data, b':', 0), Some(5));
        assert_eq!(find_byte(data, b':', 6), None);

        assert_eq!(find_byte(data, b'w', 0), Some(6));
    }

    #[test]
    fn test_extract_info_bytes() {
        let data = b"d8:announce3:url4:infod4:name4:test12:piece lengthi16384eee";
        let info_bytes = extract_info_bytes(data).unwrap();
        assert_eq!(info_bytes, b"d4:name4:test12:piece lengthi16384ee");
    }

    #[test]
    fn test_extract_info_bytes_missing_info() {
        let data = b"d8:announce3:urle";
        let result = extract_info_bytes(data);
        assert!(result.is_err());
    }
}
