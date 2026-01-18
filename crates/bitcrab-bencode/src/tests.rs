//! Unit tests for the bitcrab-bencode crate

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

#[test]
fn test_parse_bencode_main_entry() {
    let data = b"d3:fooi42ee";
    let value = parse_bencode(data).unwrap();
    let dict = value.get_dict().unwrap();
    assert_eq!(dict.get("foo").unwrap().get_integer(), Some(42));
}
