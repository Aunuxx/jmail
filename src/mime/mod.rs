//! Minimal RFC 5322 / MIME parsing and construction for JMAP Email objects.
//!
//! Hand-rolled to avoid heavyweight dependencies on the Worker target. The
//! parser is best-effort by design (RFC 8621 expects lenient handling of
//! broken mail); the builder covers the message shapes Email/set creation
//! produces (single text, multipart/alternative, multipart/mixed with
//! attachments, and explicit bodyStructure trees).

pub mod build;
pub mod decode;
pub mod fields;
pub mod parse;

pub use build::{
    PartContent, PartSpec, build_message, encode_address, encode_address_list,
    encode_header_text, quote_parameter_value,
};
pub use fields::{
    AddressEntry, ParsedAddress, parse_address_entries, parse_addresses, parse_grouped_addresses,
    parse_http_date, parse_message_ids, parse_urls, format_rfc5322_date,
};
pub use parse::{
    ParsedMessage, RawPart, body_value_text, build_structure, decompose, decoded_content,
    header_lookup, header_lookup_all, parse_message, part_filename, part_to_email_body_part,
};