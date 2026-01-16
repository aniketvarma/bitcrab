use std::collections::HashMap;

/// Represents a Bencode value which can be an Integer, String, List, or Dictionary.
#[derive(Debug, Clone, PartialEq)]
pub enum BencodeValue {
    Integer(i64),
    String(Vec<u8>),
    List(Vec<BencodeValue>),
    Dict(HashMap<String, BencodeValue>),
}

pub fn parse(data: &[u8]) -> Result<BencodeValue, String> {
    let (value, _pos) = parse_bencode_recursive(data, 0)?;
    Ok(value)
}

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

pub fn find_byte(data: &[u8], target: u8, start: usize) -> Option<usize> {
    let data = &data[start..];
    let byte_pos = data.iter().position(|&x| x == target);
    byte_pos.map(|p| p + start)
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
}
