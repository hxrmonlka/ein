use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// GPT partition names occupy a 72-byte UTF-16LE field, so a label is
/// limited to 36 UTF-16 code units. The limit counts code units, not
/// Unicode scalar values or UTF-8 bytes: one supplementary-plane
/// character consumes two code units while one BMP character consumes
/// one.
pub const MAX_PARTITION_LABEL_LENGTH: usize = 36;

fn validate_uuid(value: &str) -> Result<String, UuidError> {
    if value.chars().count() != 36 {
        return Err(UuidError::Length);
    }
    for (position, character) in value.chars().enumerate() {
        match position {
            8 | 13 | 18 | 23 => {
                if character != '-' {
                    return Err(UuidError::Separator);
                }
            }
            _ => {
                if !character.is_ascii_hexdigit() {
                    return Err(UuidError::Character {
                        character,
                        position,
                    });
                }
            }
        }
    }
    Ok(value.to_ascii_lowercase())
}

const MBR_PARTUUID_LENGTH: usize = 11;
const MBR_PARTUUID_SEPARATOR: usize = 8;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UuidError {
    #[error("UUID must have 36 characters")]
    Length,
    #[error("UUID must separate its groups with hyphens")]
    Separator,
    #[error("UUID contains invalid character {character:?} at position {position}")]
    Character { character: char, position: usize },
}

/// The string forms a Linux PARTUUID identity can take. A PARTUUID
/// identifies one partition of a partition table and is distinct from
/// a filesystem UUID.
///
/// libblkid emits exactly two string forms: GPT partitions carry a
/// canonical lowercase dashed GUID, and MBR (dos) partitions carry the
/// four-byte disk signature formatted as eight lowercase hex digits
/// followed by the partition number formatted as two lowercase hex
/// digits (`blkid_partition_gen_uuid` uses `"%08x-%02x"`, and runs
/// only when the probed disk signature is non-zero), so an MBR
/// identity always carries a non-zero disk signature. The two shapes
/// are disjoint, so a validated value records its format without
/// claiming anything about the partition table of any disk; the
/// variant describes the identity string only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionUuidFormat {
    /// GPT identity: the canonical string holds the lowercase dashed
    /// GUID.
    Gpt,
    /// MBR identity: the disk signature and the partition number the
    /// canonical string was built from.
    Mbr { signature: u32, partition: u8 },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PartitionUuidError {
    #[error("GPT PARTUUID is not a valid GUID: {0}")]
    Gpt(#[from] UuidError),
    #[error("PARTUUID must be a 36-character GPT GUID or an 11-character MBR signature reference")]
    Form,
    #[error("MBR PARTUUID contains invalid character {character:?} at position {position}")]
    MbrCharacter { character: char, position: usize },
    #[error("MBR PARTUUID partition numbers start at 1")]
    MbrZero,
    #[error("MBR PARTUUID requires a non-zero disk signature")]
    MbrSignatureZero,
}

/// Validates a PARTUUID string and builds its canonical form.
///
/// This is the domain-identity validator: it decides which identity
/// strings [`PartitionUuid`] can represent, independently of whether a
/// standard udev rule exposes a symlink for the identity. The
/// `/dev/disk/by-partuuid/` reference parser validates through this
/// function and therefore accepts exactly the same shapes, so a
/// reference can never pass path validation while the domain type
/// cannot represent it; the udev side of the evidence is documented on
/// [`validate_partuuid_reference`].
///
/// The MBR suffix is a partition number in two hex digits: blkid only
/// emits two digits for partition numbers up to 255, and the domain
/// models partition numbers as `u8`, so longer suffixes are rejected
/// instead of being accepted unrepresentably.
///
/// An MBR identity also requires a non-zero disk signature: the dos
/// prober reads the four-byte signature with `mbr_get_id()` and only
/// calls `blkid_parttable_set_id()` when it is non-zero
/// (libblkid/src/partitions/dos.c, identical from v2.40 through
/// master), and `blkid_partition_gen_uuid()` returns an error for a
/// table without an ID, so a zero-signature disk exports no
/// `PART_ENTRY_UUID` and udev never creates a matching symlink. A
/// string like `00000000-01` is therefore not an identity the
/// supported libblkid/systemd pipeline can emit and is rejected here.
fn validate_partuuid(value: &str) -> Result<PartitionUuid, PartitionUuidError> {
    let char_count = value.chars().count();
    if char_count == 36 {
        let guid = validate_uuid(value)?;
        return Ok(PartitionUuid {
            canonical: guid,
            format: PartitionUuidFormat::Gpt,
        });
    }
    if char_count == MBR_PARTUUID_LENGTH && value.chars().nth(8) == Some('-') {
        return validate_mbr_partuuid(value);
    }
    Err(PartitionUuidError::Form)
}

fn validate_mbr_partuuid(value: &str) -> Result<PartitionUuid, PartitionUuidError> {
    let mut signature = String::with_capacity(MBR_PARTUUID_SEPARATOR);
    let mut suffix = String::with_capacity(2);
    // Positions are character indices: the dispatch already established
    // 11 characters with the separator at character position 8.
    for (position, character) in value.chars().enumerate() {
        match position {
            0..=7 => signature.push(character),
            8 => {}
            9..=10 => suffix.push(character),
            _ => return Err(PartitionUuidError::Form),
        }
    }
    for (position, character) in signature.chars().enumerate() {
        if !character.is_ascii_hexdigit() {
            return Err(PartitionUuidError::MbrCharacter {
                character,
                position,
            });
        }
    }
    for (position, character) in suffix.chars().enumerate() {
        if !character.is_ascii_hexdigit() {
            return Err(PartitionUuidError::MbrCharacter {
                character,
                position: MBR_PARTUUID_SEPARATOR + 1 + position,
            });
        }
    }
    let signature = u32::from_str_radix(&signature, 16).expect("eight hex digits fit u32");
    if signature == 0 {
        return Err(PartitionUuidError::MbrSignatureZero);
    }
    let partition = u8::from_str_radix(&suffix, 16).expect("two hex digits fit u8");
    if partition == 0 {
        return Err(PartitionUuidError::MbrZero);
    }
    Ok(PartitionUuid {
        canonical: format!("{:08x}-{:02x}", signature, partition),
        format: PartitionUuidFormat::Mbr {
            signature,
            partition,
        },
    })
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FilesystemLabelError {
    #[error("filesystem label is empty")]
    Empty,
    #[error("{kind} label is {actual_bytes} bytes, exceeding the {limit_bytes}-byte limit")]
    TooLong {
        kind: FilesystemKind,
        limit_bytes: usize,
        actual_bytes: usize,
    },
    #[error("{kind} label cannot contain the character {character:?}")]
    InvalidCharacter {
        kind: FilesystemKind,
        character: char,
    },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PartitionLabelError {
    #[error("partition label is empty")]
    Empty,
    #[error("partition label exceeds {MAX_PARTITION_LABEL_LENGTH} UTF-16 code units")]
    TooLong,
    #[error("partition label contains a control character")]
    ControlCharacter,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DevicePathError {
    #[error("device path must be absolute under /dev")]
    NotUnderDev,
    #[error("device path has no name under /dev")]
    EmptyName,
    #[error("device path contains an empty path component")]
    EmptyComponent,
    #[error("device path contains the forbidden component {component:?}")]
    ForbiddenComponent { component: String },
    #[error("device path contains invalid character {character:?} at position {position}")]
    InvalidCharacter { character: char, position: usize },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PartitionPathError {
    #[error(transparent)]
    Device(#[from] DevicePathError),
    #[error("partition path must end with a partition number")]
    MissingNumber,
    #[error("partition device reference must name the device before its -partN suffix")]
    MissingIdentifier,
    #[error("partition numbers start at 1")]
    Zero,
    #[error("partition number must not have a leading zero")]
    LeadingZero,
    #[error("{name} is not a recognized partition device form")]
    UnknownForm { name: String },
    #[error("invalid PARTUUID reference {0:?}")]
    InvalidPartUuid(String),
    #[error("PARTLABEL references are limited to {MAX_PARTITION_LABEL_LENGTH} UTF-16 code units")]
    PartLabelTooLong,
    #[error("PARTLABEL reference {0:?} contains a malformed \\x escape")]
    PartLabelMalformedEscape(String),
    #[error("PARTLABEL reference {0:?} does not decode to a valid UTF-8 partition label")]
    PartLabelNotUtf8(String),
    #[error(
        "PARTLABEL reference {0:?} is not the canonical blkid_encode_string() rendering of a partition label"
    )]
    PartLabelNotCanonical(String),
    #[error("PARTLABEL reference {0:?} decodes to a label with a control character")]
    PartLabelControlCharacter(String),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PartitionNumberError {
    #[error("partition numbers start at 1")]
    Zero,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ByteSizeError {
    #[error("size must be greater than zero")]
    Zero,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum StoragePlanError {
    #[error("storage preparation requires at least one partition")]
    Empty,
    #[error("partition numbers must be strictly increasing: {previous} is not before {next}")]
    Unordered { previous: u8, next: u8 },
}

/// Characters mkfs.fat refuses in a volume label
/// (validate_volume_label in dosfstools src/common.c: bytes 0x22,
/// 0x2A-0x2C, 0x2E, 0x2F, 0x3A-0x3F, 0x5B-0x5D, 0x7C; bytes below 0x20
/// are refused separately and covered here by the control-character
/// check).
const VFAT_FORBIDDEN_LABEL_CHARACTERS: [char; 16] = [
    '"', '*', '+', ',', '.', '/', ':', ';', '<', '=', '>', '?', '[', '\\', ']', '|',
];

fn validate_filesystem_label(
    kind: FilesystemKind,
    value: &str,
) -> Result<(), FilesystemLabelError> {
    if value.is_empty() {
        return Err(FilesystemLabelError::Empty);
    }
    match kind {
        FilesystemKind::Vfat => {
            // Ein's own restriction, not a dosfstools limitation: see
            // [`FilesystemKind::label_limit_bytes`].
            if let Some(character) = value
                .chars()
                .find(|character| !character.is_ascii() || character.is_control())
            {
                return Err(FilesystemLabelError::InvalidCharacter { kind, character });
            }
            if value.len() > kind.label_limit_bytes() {
                return Err(FilesystemLabelError::TooLong {
                    kind,
                    limit_bytes: kind.label_limit_bytes(),
                    actual_bytes: value.len(),
                });
            }
            if let Some(character) = value
                .chars()
                .find(|character| VFAT_FORBIDDEN_LABEL_CHARACTERS.contains(character))
            {
                return Err(FilesystemLabelError::InvalidCharacter { kind, character });
            }
            if value.starts_with(' ') {
                return Err(FilesystemLabelError::InvalidCharacter {
                    kind,
                    character: ' ',
                });
            }
        }
        FilesystemKind::Ext4 | FilesystemKind::Btrfs => {
            if let Some(character) = value.chars().find(|character| character.is_control()) {
                return Err(FilesystemLabelError::InvalidCharacter { kind, character });
            }
            if value.len() > kind.label_limit_bytes() {
                return Err(FilesystemLabelError::TooLong {
                    kind,
                    limit_bytes: kind.label_limit_bytes(),
                    actual_bytes: value.len(),
                });
            }
        }
    }
    Ok(())
}

fn validate_partition_label(value: &str) -> Result<(), PartitionLabelError> {
    if value.is_empty() {
        return Err(PartitionLabelError::Empty);
    }
    if value.encode_utf16().count() > MAX_PARTITION_LABEL_LENGTH {
        return Err(PartitionLabelError::TooLong);
    }
    if value.chars().any(char::is_control) {
        return Err(PartitionLabelError::ControlCharacter);
    }
    Ok(())
}

/// Decodes the escaped bytes of a `/dev/disk/by-partlabel/` path
/// component back into the bytes of the partition label it names.
///
/// udev derives the symlink name from the UTF-8 rendering of the GPT
/// label with `blkid_encode_string()`, which copies valid UTF-8
/// sequences through unchanged and escapes `\` and every byte outside
/// its ASCII allow-list as `\xNN`. A raw backslash therefore only ever
/// starts such an escape, and one escape always yields exactly one
/// label byte (util-linux libblkid/src/encode.c).
///
/// Decoding alone does not establish that a component is such an
/// encoding: every unescaped byte is copied as-is, so a component can
/// decode to a label even though udev would have escaped parts of it.
/// [`validate_partlabel_reference`] checks canonicality by re-encoding.
fn decode_partlabel_reference(name: &str) -> Result<Vec<u8>, PartitionPathError> {
    let bytes = name.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'\\' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 4 > bytes.len() || bytes[index + 1] != b'x' {
            return Err(PartitionPathError::PartLabelMalformedEscape(
                name.to_owned(),
            ));
        }
        let (high, low) = match (
            hex_digit_value(bytes[index + 2]),
            hex_digit_value(bytes[index + 3]),
        ) {
            (Some(high), Some(low)) => (high, low),
            _ => {
                return Err(PartitionPathError::PartLabelMalformedEscape(
                    name.to_owned(),
                ));
            }
        };
        decoded.push(high * 16 + low);
        index += 4;
    }
    Ok(decoded)
}

fn hex_digit_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Bytes the encoder copies verbatim in addition to ASCII letters and
/// digits (`is_whitelisted` in util-linux libblkid/src/encode.c;
/// `blkid_encode_string()` passes no extra allow-list).
const PARTLABEL_ENCODER_VERBATIM_BYTES: &[u8] = b"#+-.:=@_";

fn partlabel_encoder_copies_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || PARTLABEL_ENCODER_VERBATIM_BYTES.contains(&byte)
}

/// Returns the length of the UTF-8 sequence starting at `bytes` when
/// the encoder's own validator accepts it, and `None` otherwise.
///
/// Port of `utf8_encoded_valid_unichar` (util-linux
/// libblkid/src/encode.c). This is deliberately not
/// `str::from_utf8`: upstream also rejects the noncharacters
/// U+FDD0..U+FDEF and U+*FFFE/U+*FFFF, overlong forms, and surrogate
/// values, and the encoder escapes the bytes of rejected sequences
/// individually instead of copying them through.
fn blkid_utf8_sequence_len(bytes: &[u8]) -> Option<usize> {
    let lead = *bytes.first()?;
    let expected_len = match lead {
        0x00..=0x7f => return Some(1),
        lead if (lead & 0xe0) == 0xc0 => 2,
        lead if (lead & 0xf0) == 0xe0 => 3,
        lead if (lead & 0xf8) == 0xf0 => 4,
        lead if (lead & 0xfc) == 0xf8 => 5,
        lead if (lead & 0xfe) == 0xfc => 6,
        _ => return None,
    };
    // Upstream validates a NUL-terminated string, so fewer remaining
    // bytes than the expected length fail the validator.
    if bytes.len() < expected_len {
        return None;
    }
    let sequence = &bytes[..expected_len];
    // Every byte of the expected sequence must have its high bit set.
    if sequence.iter().any(|byte| (byte & 0x80) != 0x80) {
        return None;
    }
    let mut unichar: u32 = match expected_len {
        2 => (sequence[0] & 0x1f) as u32,
        3 => (sequence[0] & 0x0f) as u32,
        4 => (sequence[0] & 0x07) as u32,
        5 => (sequence[0] & 0x03) as u32,
        _ => (sequence[0] & 0x01) as u32,
    };
    for &byte in &sequence[1..] {
        if (byte & 0xc0) != 0x80 {
            return None;
        }
        unichar <<= 6;
        unichar |= u32::from(byte & 0x3f);
    }
    // The decoded value must need exactly the observed length, which
    // rejects overlong forms (upstream
    // `utf8_unichar_to_encoded_len`).
    let canonical_len = if unichar < 0x80 {
        1
    } else if unichar < 0x800 {
        2
    } else if unichar < 0x10000 {
        3
    } else if unichar < 0x200000 {
        4
    } else if unichar < 0x4000000 {
        5
    } else {
        6
    };
    if canonical_len != expected_len {
        return None;
    }
    // The value must stay inside the range upstream accepts
    // (`utf8_unichar_valid_range`): Unicode scalar values without
    // surrogates or noncharacters. Five- and six-byte forms exceed the
    // scalar limit and are rejected here as well.
    if unichar > 0x10ffff
        || (unichar & 0xfffff800) == 0xd800
        || (0xfdd0..0xfdf0).contains(&unichar)
        || (unichar & 0xffff) == 0xffff
    {
        return None;
    }
    Some(expected_len)
}

/// Re-encodes a decoded label with the behavior of libblkid's
/// `blkid_encode_string()` (util-linux libblkid/src/encode.c): bytes
/// on the allow-list are copied verbatim, backslash and every other
/// ASCII byte are escaped as lowercase `\xNN`, and multibyte sequences
/// its UTF-8 validator accepts are copied through unchanged.
fn encode_partlabel_reference(label: &str) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    let bytes = label.as_bytes();
    let mut encoded = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if let Some(sequence_len) = blkid_utf8_sequence_len(&bytes[index..]) {
            if sequence_len > 1 {
                let sequence = &bytes[index..index + sequence_len];
                encoded.push_str(std::str::from_utf8(sequence).expect("validated UTF-8 sequence"));
                index += sequence_len;
                continue;
            }
        }
        let byte = bytes[index];
        if byte == b'\\' || !partlabel_encoder_copies_byte(byte) {
            // Upstream escapes through snprintf("\\x%02x"), which uses
            // lowercase hexadecimal digits.
            encoded.push('\\');
            encoded.push('x');
            encoded.push(HEX_DIGITS[usize::from(byte >> 4)] as char);
            encoded.push(HEX_DIGITS[usize::from(byte & 0x0f)] as char);
        } else {
            encoded.push(byte as char);
        }
        index += 1;
    }
    encoded
}

/// Validates the name of a `/dev/disk/by-partlabel/` reference.
///
/// The path component and the stored GPT label are not interchangeable:
/// the component must be the canonical `blkid_encode_string()`
/// rendering of the label's UTF-8 form. systemd binds the libblkid
/// encoder for `ID_PART_ENTRY_NAME` and the standard storage rules link
/// `disk/by-partlabel/$env{ID_PART_ENTRY_NAME}` for GPT partitions, so
/// a reference that merely decodes to something label-shaped does not
/// name a symlink udev would create. The component is decoded (see
/// [`decode_partlabel_reference`]), re-encoded with upstream-equivalent
/// behavior (see [`encode_partlabel_reference`]), and the result must
/// equal the original component byte for byte: raw bytes the encoder
/// would have escaped, escapes of bytes the encoder would have copied
/// verbatim, and uppercase escape digits all fail this comparison as
/// [`PartitionPathError::PartLabelNotCanonical`]. The decoded label is
/// never rewritten or truncated: it must be valid UTF-8, must not
/// contain control characters, and must fit the 36 UTF-16 code-unit
/// limit of [`PartitionLabel`]. Characters such as spaces arrive
/// escaped as `\xNN` and are legal once decoded.
fn validate_partlabel_reference(name: &str) -> Result<(), PartitionPathError> {
    let decoded = decode_partlabel_reference(name)?;
    let label = String::from_utf8(decoded)
        .map_err(|_| PartitionPathError::PartLabelNotUtf8(name.to_owned()))?;
    if encode_partlabel_reference(&label) != name {
        return Err(PartitionPathError::PartLabelNotCanonical(name.to_owned()));
    }
    if label.chars().any(char::is_control) {
        return Err(PartitionPathError::PartLabelControlCharacter(
            name.to_owned(),
        ));
    }
    if label.encode_utf16().count() > MAX_PARTITION_LABEL_LENGTH {
        return Err(PartitionPathError::PartLabelTooLong);
    }
    Ok(())
}

fn validate_device_path(value: &str) -> Result<(), DevicePathError> {
    for (position, character) in value.chars().enumerate() {
        if character.is_whitespace() || character.is_control() {
            return Err(DevicePathError::InvalidCharacter {
                character,
                position,
            });
        }
    }
    let Some(rest) = value.strip_prefix("/dev/") else {
        return Err(DevicePathError::NotUnderDev);
    };
    if rest.is_empty() {
        return Err(DevicePathError::EmptyName);
    }
    for component in rest.split('/') {
        match component {
            "" => return Err(DevicePathError::EmptyComponent),
            "." | ".." => {
                return Err(DevicePathError::ForbiddenComponent {
                    component: component.to_owned(),
                });
            }
            _ => {}
        }
    }
    Ok(())
}

fn is_device_index(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
}

fn is_letter_partition_stem(stem: &str) -> bool {
    ["sd", "vd", "hd"]
        .iter()
        .any(|prefix| match stem.strip_prefix(prefix) {
            Some(rest) => !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_lowercase()),
            None => false,
        })
}

fn is_p_form_stem(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("nvme") {
        if let Some((controller, namespace)) = rest.split_once('n') {
            if is_device_index(controller) && is_device_index(namespace) {
                return true;
            }
        }
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        return is_device_index(rest);
    }
    if let Some(rest) = name.strip_prefix("loop") {
        return is_device_index(rest);
    }
    if let Some(rest) = name.strip_prefix("md") {
        return is_device_index(rest);
    }
    false
}

fn is_whole_device_form(name: &str) -> bool {
    if is_letter_partition_stem(name) {
        return true;
    }
    is_p_form_stem(name)
}

fn p_suffix(name: &str) -> Option<(&str, &str)> {
    let index = name.rfind('p')?;
    let digits = &name[index + 1..];
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((&name[..index], digits))
}

fn trailing_digit_run(name: &str) -> Option<(&str, &str)> {
    let digits = name
        .chars()
        .rev()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let split = name.len() - digits;
    Some((&name[..split], &name[split..]))
}

fn validate_partition_digits(digits: &str) -> Result<(), PartitionPathError> {
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(PartitionPathError::MissingNumber);
    }
    if digits == "0" {
        return Err(PartitionPathError::Zero);
    }
    if digits.starts_with('0') {
        return Err(PartitionPathError::LeadingZero);
    }
    Ok(())
}

fn validate_named_partition(name: &str) -> Result<(), PartitionPathError> {
    if is_whole_device_form(name) {
        return Err(PartitionPathError::MissingNumber);
    }
    if let Some((prefix, digits)) = p_suffix(name) {
        if is_p_form_stem(prefix) {
            return validate_partition_digits(digits);
        }
    }
    if let Some((stem, digits)) = trailing_digit_run(name) {
        if is_letter_partition_stem(stem) {
            return validate_partition_digits(digits);
        }
        return Err(PartitionPathError::UnknownForm {
            name: name.to_owned(),
        });
    }
    Err(PartitionPathError::MissingNumber)
}

fn validate_by_id_or_path_partition(name: &str) -> Result<(), PartitionPathError> {
    let Some(index) = name.rfind("-part") else {
        return Err(PartitionPathError::MissingNumber);
    };
    if index == 0 {
        return Err(PartitionPathError::MissingIdentifier);
    }
    validate_partition_digits(&name[index + "-part".len()..])
}

/// Validates the name of a `/dev/disk/by-partuuid/` reference against
/// the standard udev path contract.
///
/// systemd's persistent storage rules create
/// `disk/by-partuuid/$env{ID_PART_ENTRY_UUID}` whenever the blkid
/// builtin exported `ID_PART_ENTRY_UUID`; the rule carries no
/// `ID_PART_ENTRY_SCHEME` gate, in contrast to the GPT-gated
/// by-partlabel rule (systemd rules.d/60-persistent-storage.rules;
/// identical from v246 through v262.2, the version NixOS unstable
/// ships). libblkid exports `PART_ENTRY_UUID` for GPT partitions as
/// the dashed GUID and for dos/MBR partitions as the pseudo UUID
/// `<signature>-%02x` (`blkid_partition_gen_uuid`, reached for every
/// primary and logical partition whose disk signature is non-zero),
/// and systemd's blkid builtin copies the value verbatim into
/// `ID_PART_ENTRY_UUID`. Both shapes are therefore standard symlink
/// names and both are accepted here; conversely, a zero disk signature
/// yields no `PART_ENTRY_UUID` at all (`dos.c` only sets the table ID
/// for a non-zero signature and `blkid_partition_gen_uuid()` fails
/// without one), so udev never creates
/// `disk/by-partuuid/00000000-...` and such names are rejected through
/// the shared [`validate_partuuid`] contract.
///
/// This is still a string-level contract and stays separate from
/// [`validate_partuuid`]: domain validity does not imply that a
/// particular system creates the link, because link creation also
/// depends on the device matching the rules' kernel name patterns.
fn validate_partuuid_reference(name: &str) -> Result<(), PartitionPathError> {
    validate_partuuid(name)
        .map(|_| ())
        .map_err(|_| PartitionPathError::InvalidPartUuid(name.to_owned()))
}

fn validate_partition_path(value: &str) -> Result<(), PartitionPathError> {
    validate_device_path(value)?;
    let rest = &value["/dev/".len()..];
    let components: Vec<&str> = rest.split('/').collect();
    let name = components[components.len() - 1];
    if components.len() == 3 && components[0] == "disk" {
        match components[1] {
            "by-partuuid" => return validate_partuuid_reference(name),
            "by-partlabel" => return validate_partlabel_reference(name),
            "by-uuid" | "by-label" => return Err(PartitionPathError::MissingNumber),
            "by-id" | "by-path" => return validate_by_id_or_path_partition(name),
            _ => {}
        }
    }
    validate_named_partition(name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DevicePath(String);

impl DevicePath {
    fn validate(value: &str) -> Result<(), DevicePathError> {
        validate_device_path(value)
    }
}

impl TryFrom<&str> for DevicePath {
    type Error = DevicePathError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for DevicePath {
    type Error = DevicePathError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)?;
        Ok(Self(value))
    }
}

impl From<DevicePath> for String {
    fn from(value: DevicePath) -> Self {
        value.0
    }
}

impl AsRef<str> for DevicePath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DevicePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PartitionPath(String);

impl PartitionPath {
    fn validate(value: &str) -> Result<(), PartitionPathError> {
        validate_partition_path(value)
    }
}

impl TryFrom<&str> for PartitionPath {
    type Error = PartitionPathError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for PartitionPath {
    type Error = PartitionPathError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)?;
        Ok(Self(value))
    }
}

impl From<PartitionPath> for String {
    fn from(value: PartitionPath) -> Self {
        value.0
    }
}

impl AsRef<str> for PartitionPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PartitionPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct PartitionNumber(u8);

impl PartitionNumber {
    pub const fn get(&self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for PartitionNumber {
    type Error = PartitionNumberError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if value == 0 {
            return Err(PartitionNumberError::Zero);
        }
        Ok(Self(value))
    }
}

impl From<PartitionNumber> for u8 {
    fn from(value: PartitionNumber) -> Self {
        value.0
    }
}

impl fmt::Display for PartitionNumber {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct ByteSize(u64);

impl ByteSize {
    pub const fn get(&self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for ByteSize {
    type Error = ByteSizeError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value == 0 {
            return Err(ByteSizeError::Zero);
        }
        Ok(Self(value))
    }
}

impl From<ByteSize> for u64 {
    fn from(value: ByteSize) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FilesystemUuid(String);

impl FilesystemUuid {
    fn validate(value: &str) -> Result<String, UuidError> {
        validate_uuid(value)
    }
}

impl TryFrom<&str> for FilesystemUuid {
    type Error = UuidError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Ok(Self(Self::validate(value)?))
    }
}

impl TryFrom<String> for FilesystemUuid {
    type Error = UuidError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Ok(Self(Self::validate(&value)?))
    }
}

impl From<FilesystemUuid> for String {
    fn from(value: FilesystemUuid) -> Self {
        value.0
    }
}

impl AsRef<str> for FilesystemUuid {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FilesystemUuid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A validated PARTUUID identity string.
///
/// This is the domain model of the identity, not of a udev symlink:
/// holding a [`PartitionUuid`] does not mean a particular system
/// exposes `/dev/disk/by-partuuid/<value>` for it. That path contract
/// is documented on [`validate_partuuid_reference`]. A [`PartitionUuid`]
/// is also distinct from [`FilesystemUuid`], which identifies a
/// filesystem, not a partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PartitionUuid {
    canonical: String,
    format: PartitionUuidFormat,
}

impl PartitionUuid {
    fn validate(value: &str) -> Result<Self, PartitionUuidError> {
        validate_partuuid(value)
    }

    /// The validated format of this identity.
    pub fn kind(&self) -> &PartitionUuidFormat {
        &self.format
    }
}

impl TryFrom<&str> for PartitionUuid {
    type Error = PartitionUuidError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)
    }
}

impl TryFrom<String> for PartitionUuid {
    type Error = PartitionUuidError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)
    }
}

impl From<PartitionUuid> for String {
    fn from(value: PartitionUuid) -> Self {
        value.canonical
    }
}

impl AsRef<str> for PartitionUuid {
    fn as_ref(&self) -> &str {
        &self.canonical
    }
}

impl fmt::Display for PartitionUuid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.canonical)
    }
}

/// A filesystem label validated against the rules of a specific
/// [`FilesystemKind`]. A label without its kind cannot be constructed:
/// limits and accepted characters differ per filesystem, so validation
/// happens through [`FilesystemLabel::new`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(into = "String")]
pub struct FilesystemLabel(String);

impl FilesystemLabel {
    /// Creates a label accepted by the mkfs utility of `kind`.
    pub fn new(kind: FilesystemKind, value: &str) -> Result<Self, FilesystemLabelError> {
        validate_filesystem_label(kind, value)?;
        Ok(Self(value.to_owned()))
    }
}

impl From<FilesystemLabel> for String {
    fn from(value: FilesystemLabel) -> Self {
        value.0
    }
}

impl AsRef<str> for FilesystemLabel {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FilesystemLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PartitionLabel(String);

impl PartitionLabel {
    fn validate(value: &str) -> Result<(), PartitionLabelError> {
        validate_partition_label(value)
    }
}

impl TryFrom<&str> for PartitionLabel {
    type Error = PartitionLabelError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for PartitionLabel {
    type Error = PartitionLabelError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)?;
        Ok(Self(value))
    }
}

impl From<PartitionLabel> for String {
    fn from(value: PartitionLabel) -> Self {
        value.0
    }
}

impl AsRef<str> for PartitionLabel {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PartitionLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilesystemKind {
    Ext4,
    Btrfs,
    Vfat,
}

impl FilesystemKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ext4 => "ext4",
            Self::Btrfs => "btrfs",
            Self::Vfat => "vfat",
        }
    }

    /// Maximum label size accepted by the mkfs utility of this kind.
    ///
    /// ext4 keeps the label in a fixed 16-byte superblock field
    /// (s_volume_name; e2label(8) and tune2fs(8) document it as
    /// "16 characters" and would truncate longer input). btrfs stores
    /// the label in a 256-byte superblock field; mkfs.btrfs rejects a
    /// label whose byte length reaches BTRFS_LABEL_SIZE (256), so 255
    /// bytes are the last accepted length (mkfs/main.c).
    ///
    /// vfat stores an 11-byte OEM-codepage label. dosfstools itself is
    /// not ASCII-only: mkfs.fat converts the label from the locale
    /// charset to a DOS codepage (default CP850, see --codepage) and
    /// dies only when a character cannot be converted (mkfs.fat.c,
    /// charconv.c).
    ///
    /// Ein nevertheless restricts vfat labels to ASCII as a deliberate
    /// domain-model policy: ASCII bytes are identical in every codepage,
    /// so the stored plan is byte-identical to the label that will end
    /// up on disk regardless of the operator's locale or the selected
    /// codepage. For ASCII, characters and bytes coincide, so the
    /// 11-byte limit is also an 11-character limit.
    pub const fn label_limit_bytes(&self) -> usize {
        match self {
            Self::Ext4 => 16,
            Self::Btrfs => 255,
            Self::Vfat => 11,
        }
    }
}

impl fmt::Display for FilesystemKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "PlannedFilesystemData")]
pub struct PlannedFilesystem {
    kind: FilesystemKind,
    label: Option<FilesystemLabel>,
    uuid: Option<FilesystemUuid>,
}

impl PlannedFilesystem {
    pub fn new(
        kind: FilesystemKind,
        label: Option<&str>,
        uuid: Option<FilesystemUuid>,
    ) -> Result<Self, FilesystemLabelError> {
        let label = match label {
            Some(value) => Some(FilesystemLabel::new(kind, value)?),
            None => None,
        };
        Ok(Self { kind, label, uuid })
    }

    pub const fn kind(&self) -> FilesystemKind {
        self.kind
    }

    pub const fn label(&self) -> Option<&FilesystemLabel> {
        self.label.as_ref()
    }

    pub const fn uuid(&self) -> Option<&FilesystemUuid> {
        self.uuid.as_ref()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlannedFilesystemData {
    kind: FilesystemKind,
    label: Option<String>,
    uuid: Option<FilesystemUuid>,
}

impl TryFrom<PlannedFilesystemData> for PlannedFilesystem {
    type Error = FilesystemLabelError;

    fn try_from(value: PlannedFilesystemData) -> Result<Self, Self::Error> {
        Self::new(value.kind, value.label.as_deref(), value.uuid)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartitionPlan {
    number: PartitionNumber,
    size: Option<ByteSize>,
    #[serde(rename = "partuuid")]
    part_uuid: Option<PartitionUuid>,
    label: Option<PartitionLabel>,
    filesystem: Option<PlannedFilesystem>,
}

impl PartitionPlan {
    pub fn new(
        number: PartitionNumber,
        size: Option<ByteSize>,
        part_uuid: Option<PartitionUuid>,
        label: Option<PartitionLabel>,
        filesystem: Option<PlannedFilesystem>,
    ) -> Self {
        Self {
            number,
            size,
            part_uuid,
            label,
            filesystem,
        }
    }

    pub const fn number(&self) -> PartitionNumber {
        self.number
    }

    pub const fn size(&self) -> Option<ByteSize> {
        self.size
    }

    pub const fn part_uuid(&self) -> Option<&PartitionUuid> {
        self.part_uuid.as_ref()
    }

    pub const fn label(&self) -> Option<&PartitionLabel> {
        self.label.as_ref()
    }

    pub const fn filesystem(&self) -> Option<&PlannedFilesystem> {
        self.filesystem.as_ref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoragePreparationPlanData")]
pub struct StoragePreparationPlan {
    device: DevicePath,
    partitions: Vec<PartitionPlan>,
}

impl StoragePreparationPlan {
    pub fn new(
        device: DevicePath,
        partitions: Vec<PartitionPlan>,
    ) -> Result<Self, StoragePlanError> {
        if partitions.is_empty() {
            return Err(StoragePlanError::Empty);
        }
        for window in partitions.windows(2) {
            let previous = window[0].number.get();
            let next = window[1].number.get();
            if previous >= next {
                return Err(StoragePlanError::Unordered { previous, next });
            }
        }
        Ok(Self { device, partitions })
    }

    pub const fn device(&self) -> &DevicePath {
        &self.device
    }

    pub fn partitions(&self) -> &[PartitionPlan] {
        &self.partitions
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoragePreparationPlanData {
    device: DevicePath,
    partitions: Vec<PartitionPlan>,
}

impl TryFrom<StoragePreparationPlanData> for StoragePreparationPlan {
    type Error = StoragePlanError;

    fn try_from(value: StoragePreparationPlanData) -> Result<Self, Self::Error> {
        Self::new(value.device, value.partitions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(value: &str) -> FilesystemUuid {
        FilesystemUuid::try_from(value).unwrap()
    }

    #[test]
    fn accepts_device_paths() {
        assert_eq!(
            DevicePath::try_from("/dev/sda").unwrap().as_ref(),
            "/dev/sda"
        );
        assert_eq!(
            DevicePath::try_from("/dev/nvme0n1").unwrap().as_ref(),
            "/dev/nvme0n1"
        );
        assert_eq!(
            DevicePath::try_from("/dev/disk/by-id/ata-WDC_WD40EFRX")
                .unwrap()
                .as_ref(),
            "/dev/disk/by-id/ata-WDC_WD40EFRX"
        );
        assert_eq!(
            DevicePath::try_from("/dev/disk/by-path/pci-0000:03:00.0-ata-1")
                .unwrap()
                .as_ref(),
            "/dev/disk/by-path/pci-0000:03:00.0-ata-1"
        );
    }

    #[test]
    fn rejects_device_paths_outside_dev() {
        assert_eq!(
            DevicePath::try_from("sda"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/dev"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/devx/sda"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/etc/shadow"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/dev/"),
            Err(DevicePathError::EmptyName)
        );
    }

    #[test]
    fn rejects_traversal_and_empty_components() {
        assert_eq!(
            DevicePath::try_from("/dev/../sda"),
            Err(DevicePathError::ForbiddenComponent {
                component: "..".to_owned()
            })
        );
        assert_eq!(
            DevicePath::try_from("/dev/../../etc/shadow"),
            Err(DevicePathError::ForbiddenComponent {
                component: "..".to_owned()
            })
        );
        assert_eq!(
            DevicePath::try_from("/dev/disk/by-id/../../sda"),
            Err(DevicePathError::ForbiddenComponent {
                component: "..".to_owned()
            })
        );
        assert_eq!(
            DevicePath::try_from("/dev/./sda"),
            Err(DevicePathError::ForbiddenComponent {
                component: ".".to_owned()
            })
        );
        assert_eq!(
            DevicePath::try_from("/dev//sda"),
            Err(DevicePathError::EmptyComponent)
        );
        assert_eq!(
            DevicePath::try_from("/dev/sda/"),
            Err(DevicePathError::EmptyComponent)
        );
    }

    #[test]
    fn rejects_device_paths_with_invalid_characters() {
        assert!(matches!(
            DevicePath::try_from("/dev/sd a"),
            Err(DevicePathError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            DevicePath::try_from("/dev/sd\tb"),
            Err(DevicePathError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            DevicePath::try_from("/dev/sd\0c"),
            Err(DevicePathError::InvalidCharacter { .. })
        ));
    }

    #[test]
    fn accepts_partition_paths() {
        let accepted = [
            "/dev/sda1",
            "/dev/sda11",
            "/dev/sdaa12",
            "/dev/sdap1",
            "/dev/vda2",
            "/dev/hda1",
            "/dev/nvme0n1p1",
            "/dev/nvme1n1p3",
            "/dev/mmcblk0p2",
            "/dev/loop0p1",
            "/dev/md0p1",
            "/dev/md127p3",
            "/dev/disk/by-id/ata-WDC_WD40EFRX-68N32N0_WD-WCC7K3-part1",
            "/dev/disk/by-path/pci-0000:03:00.0-ata-1-part2",
            "/dev/disk/by-partuuid/123e4567-e89b-12d3-a456-426614174000",
            "/dev/disk/by-partuuid/1234abcd-01",
            "/dev/disk/by-partlabel/nixos-root",
        ];
        for path in accepted {
            let parsed =
                PartitionPath::try_from(path).unwrap_or_else(|error| panic!("{path}: {error}"));
            assert_eq!(parsed.as_ref(), path);
        }
    }

    #[test]
    fn rejects_partition_paths_without_partition_number() {
        let rejected: [(&str, PartitionPathError); 6] = [
            ("/dev/sda", PartitionPathError::MissingNumber),
            ("/dev/nvme0n1", PartitionPathError::MissingNumber),
            ("/dev/sdaX", PartitionPathError::MissingNumber),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX",
                PartitionPathError::MissingNumber,
            ),
            (
                "/dev/disk/by-uuid/123e4567-e89b-12d3-a456-426614174000",
                PartitionPathError::MissingNumber,
            ),
            ("/dev/disk/by-label/ESP", PartitionPathError::MissingNumber),
        ];
        for (path, expected) in rejected {
            assert_eq!(PartitionPath::try_from(path), Err(expected), "{path}");
        }
    }

    #[test]
    fn rejects_malformed_partition_numbers_and_forms() {
        let rejected: [(&str, PartitionPathError); 7] = [
            ("/dev/sda0", PartitionPathError::Zero),
            ("/dev/sda01", PartitionPathError::LeadingZero),
            ("/dev/nvme0n1p0", PartitionPathError::Zero),
            ("/dev/nvme0n1p01", PartitionPathError::LeadingZero),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-part0",
                PartitionPathError::Zero,
            ),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-part01",
                PartitionPathError::LeadingZero,
            ),
            (
                "/dev/foo1",
                PartitionPathError::UnknownForm {
                    name: "foo1".to_owned(),
                },
            ),
        ];
        for (path, expected) in rejected {
            assert_eq!(PartitionPath::try_from(path), Err(expected), "{path}");
        }
        assert!(matches!(
            PartitionPath::try_from("/dev/sdaX1"),
            Err(PartitionPathError::UnknownForm { .. })
        ));
    }

    #[test]
    fn rejects_empty_by_id_and_by_path_identifiers() {
        for path in ["/dev/disk/by-id/-part1", "/dev/disk/by-path/-part1"] {
            assert_eq!(
                PartitionPath::try_from(path),
                Err(PartitionPathError::MissingIdentifier),
                "{path}"
            );
        }
        // Valid identifiers of either family keep working.
        assert!(
            PartitionPath::try_from("/dev/disk/by-id/ata-WDC_WD40EFRX-68N32N0_WD-WCC7K3-part1")
                .is_ok()
        );
        assert!(PartitionPath::try_from("/dev/disk/by-path/pci-0000:03:00.0-ata-1-part2").is_ok());
    }

    #[test]
    fn rejects_malformed_by_id_and_by_path_suffixes() {
        let rejected: [(&str, PartitionPathError); 7] = [
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-part",
                PartitionPathError::MissingNumber,
            ),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-partx",
                PartitionPathError::MissingNumber,
            ),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-part0",
                PartitionPathError::Zero,
            ),
            (
                "/dev/disk/by-id/ata-WDC_WD40EFRX-part01",
                PartitionPathError::LeadingZero,
            ),
            (
                "/dev/disk/by-path/pci-0000:03:00.0-ata-1-part1q",
                PartitionPathError::MissingNumber,
            ),
            (
                "/dev/disk/by-path/pci-0000:03:00.0-ata-1-part-1",
                PartitionPathError::MissingNumber,
            ),
            (
                "/dev/disk/by-path/pci-0000:03:00.0-ata-1",
                PartitionPathError::MissingNumber,
            ),
        ];
        for (path, expected) in rejected {
            assert_eq!(PartitionPath::try_from(path), Err(expected), "{path}");
        }
    }

    #[test]
    fn rejects_partition_paths_with_traversal_and_invalid_partuuid() {
        assert!(matches!(
            PartitionPath::try_from("/dev/../sda1"),
            Err(PartitionPathError::Device(
                DevicePathError::ForbiddenComponent { .. }
            ))
        ));
        assert_eq!(
            PartitionPath::try_from("/dev/sda1/"),
            Err(PartitionPathError::Device(DevicePathError::EmptyComponent))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partuuid/not-a-uuid"),
            Err(PartitionPathError::InvalidPartUuid("not-a-uuid".to_owned()))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partuuid/123e4567-e89b-12d3-a456-42661417400"),
            Err(PartitionPathError::InvalidPartUuid(
                "123e4567-e89b-12d3-a456-42661417400".to_owned()
            ))
        );
    }

    #[test]
    fn rejects_overlong_partlabel_references() {
        let long = "a".repeat(MAX_PARTITION_LABEL_LENGTH + 1);
        assert_eq!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{long}").as_str()),
            Err(PartitionPathError::PartLabelTooLong)
        );
        let exact = "a".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{exact}").as_str()).is_ok()
        );
    }

    #[test]
    fn partition_labels_measure_length_in_utf16_code_units() {
        // 36 ASCII code units: accepted; one more is rejected.
        let ascii_exact = "a".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert!(PartitionLabel::try_from(ascii_exact.as_str()).is_ok());
        let ascii_over = "a".repeat(MAX_PARTITION_LABEL_LENGTH + 1);
        assert_eq!(
            PartitionLabel::try_from(ascii_over.as_str()),
            Err(PartitionLabelError::TooLong)
        );

        // A supplementary-plane character consumes two UTF-16 code units:
        // 18 of them fill the limit exactly, 19 exceed it.
        let surrogate_exact = "\u{1F600}".repeat(18);
        assert_eq!(
            surrogate_exact.encode_utf16().count(),
            MAX_PARTITION_LABEL_LENGTH
        );
        assert!(PartitionLabel::try_from(surrogate_exact.as_str()).is_ok());
        let surrogate_over = "\u{1F600}".repeat(19);
        assert_eq!(
            surrogate_over.encode_utf16().count(),
            MAX_PARTITION_LABEL_LENGTH + 2
        );
        assert_eq!(
            PartitionLabel::try_from(surrogate_over.as_str()),
            Err(PartitionLabelError::TooLong)
        );

        // 36 Unicode scalar values, 72 UTF-16 code units: rejected even
        // though the scalar count is within the limit.
        let scalar_bait = "\u{1F600}".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert_eq!(scalar_bait.chars().count(), MAX_PARTITION_LABEL_LENGTH);
        assert_eq!(
            PartitionLabel::try_from(scalar_bait.as_str()),
            Err(PartitionLabelError::TooLong)
        );

        // BMP characters outside ASCII consume one code unit but several
        // bytes: the limit is not a byte count.
        let bmp_max = "\u{65E5}".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert_eq!(bmp_max.len(), 3 * MAX_PARTITION_LABEL_LENGTH);
        assert!(PartitionLabel::try_from(bmp_max.as_str()).is_ok());
        let multibyte_within = format!("{}ä", "\u{65E5}".repeat(MAX_PARTITION_LABEL_LENGTH - 1));
        assert_eq!(
            multibyte_within.encode_utf16().count(),
            MAX_PARTITION_LABEL_LENGTH
        );
        assert!(PartitionLabel::try_from(multibyte_within.as_str()).is_ok());
    }

    #[test]
    fn partlabel_references_decode_udev_escapes() {
        // udev renders a space as \x20: the decoded label "nixos root"
        // is a valid 10-code-unit label.
        assert_eq!(
            decode_partlabel_reference(r"nixos\x20root").unwrap(),
            b"nixos root"
        );
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/nixos\\x20root").is_ok());
        // An escaped backslash yields one backslash byte, and decoding
        // never reprocesses its own output.
        assert_eq!(decode_partlabel_reference(r"a\x5cb").unwrap(), b"a\\b");
        assert_eq!(
            decode_partlabel_reference(r"a\x5cx20b").unwrap(),
            b"a\\x20b"
        );
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x5cb").is_ok());

        // Escapes that udev could not have produced are rejected.
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/foo\\xzz"),
            Err(PartitionPathError::PartLabelMalformedEscape(
                r"foo\xzz".to_owned()
            ))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/foo\\"),
            Err(PartitionPathError::PartLabelMalformedEscape(
                r"foo\".to_owned()
            ))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/foo\\x2"),
            Err(PartitionPathError::PartLabelMalformedEscape(
                r"foo\x2".to_owned()
            ))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/foo\\X41"),
            Err(PartitionPathError::PartLabelMalformedEscape(
                r"foo\X41".to_owned()
            ))
        );

        // Decoded bytes must form a UTF-8 label and must not smuggle in
        // control characters.
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/\\xff\\xfe"),
            Err(PartitionPathError::PartLabelNotUtf8(r"\xff\xfe".to_owned()))
        );
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/a\\x0ab"),
            Err(PartitionPathError::PartLabelControlCharacter(
                r"a\x0ab".to_owned()
            ))
        );
    }

    #[test]
    fn partlabel_references_accept_verbatim_allowlist_components() {
        // is_whitelisted copies ASCII letters, digits and # + - . : = @
        // _ unchanged, so a raw component over those bytes is already
        // canonical.
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/nixos-root").is_ok());
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/ESP_2.3").is_ok());
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a#b+c:d=e@f.g-h_i").is_ok());
        // Valid multibyte UTF-8 sequences are copied through unchanged
        // rather than escaped byte by byte.
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/日本語").is_ok());
    }

    #[test]
    fn partlabel_references_reject_raw_bytes_the_encoder_escapes() {
        // None of these ASCII bytes is on the allow-list, so udev would
        // have escaped them and the raw components are not canonical.
        for raw in ["a?b", "a\"b", "a%b", "a(b"] {
            assert_eq!(
                PartitionPath::try_from(format!("/dev/disk/by-partlabel/{raw}").as_str()),
                Err(PartitionPathError::PartLabelNotCanonical(raw.to_owned())),
                "{raw}"
            );
        }
        // The canonical escaped forms of the same labels are accepted.
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x3fb").is_ok());
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x22b").is_ok());
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x25b").is_ok());
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x28b").is_ok());

        // A raw backslash is rejected before canonicality even applies:
        // the decoder only accepts `\xNN` after a backslash.
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/a\\b"),
            Err(PartitionPathError::PartLabelMalformedEscape(
                r"a\b".to_owned()
            ))
        );
        // Its canonical escaped representation is accepted.
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/a\\x5cb").is_ok());
    }

    #[test]
    fn partlabel_references_reject_escapes_of_verbatim_bytes() {
        // The encoder copies '-', '_' and 'A' verbatim, so escaping
        // them is non-canonical even though the escapes decode
        // cleanly.
        for reference in [r"a\x2db", r"a\x5fb", r"a\x41b"] {
            assert_eq!(
                PartitionPath::try_from(format!("/dev/disk/by-partlabel/{reference}").as_str()),
                Err(PartitionPathError::PartLabelNotCanonical(
                    reference.to_owned()
                )),
                "{reference}"
            );
        }
    }

    #[test]
    fn partlabel_references_reject_uppercase_escape_digits() {
        // The encoder escapes through snprintf("\\x%02x"), which emits
        // lowercase hexadecimal digits, so uppercase digits differ from
        // the canonical rendering.
        for reference in [r"a\x3Fb", r"a\x2Eb", r"a\x5Cb"] {
            assert_eq!(
                PartitionPath::try_from(format!("/dev/disk/by-partlabel/{reference}").as_str()),
                Err(PartitionPathError::PartLabelNotCanonical(
                    reference.to_owned()
                )),
                "{reference}"
            );
        }
    }

    #[test]
    fn partlabel_references_reject_escaped_multibyte_utf8() {
        // U+65E5 is a valid multibyte sequence the encoder copies
        // through unchanged, so escaping its three bytes is not
        // canonical.
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/\\xe6\\x97\\xa5"),
            Err(PartitionPathError::PartLabelNotCanonical(
                r"\xe6\x97\xa5".to_owned()
            ))
        );
        // The raw form of the same label is accepted.
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/日").is_ok());
    }

    #[test]
    fn partlabel_references_follow_the_encoder_utf8_validation() {
        // The encoder's validator is stricter than UTF-8 validity: it
        // also rejects the noncharacters U+FDD0..U+FDEF and
        // U+*FFFE/U+*FFFF, escaping their bytes individually. A raw
        // component containing such a character is therefore not
        // canonical, while its escaped form is.
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/\u{FDD0}"),
            Err(PartitionPathError::PartLabelNotCanonical(
                "\u{FDD0}".to_owned()
            ))
        );
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/\\xef\\xb7\\x90").is_ok());
        assert_eq!(
            PartitionPath::try_from("/dev/disk/by-partlabel/\u{1FFFF}"),
            Err(PartitionPathError::PartLabelNotCanonical(
                "\u{1FFFF}".to_owned()
            ))
        );
        assert!(PartitionPath::try_from("/dev/disk/by-partlabel/\\xf0\\x9f\\xbf\\xbf").is_ok());
    }

    #[test]
    fn partlabel_references_measure_the_decoded_label_in_utf16_code_units() {
        let ascii_exact = "a".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{ascii_exact}").as_str())
                .is_ok()
        );
        let ascii_over = "a".repeat(MAX_PARTITION_LABEL_LENGTH + 1);
        assert_eq!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{ascii_over}").as_str()),
            Err(PartitionPathError::PartLabelTooLong)
        );

        // 18 supplementary-plane characters fit (36 code units), 19 do
        // not (38), even though their UTF-8 components are only 72 and
        // 76 bytes.
        let surrogate_exact = "\u{1F600}".repeat(18);
        assert!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{surrogate_exact}").as_str())
                .is_ok()
        );
        let surrogate_over = "\u{1F600}".repeat(19);
        assert_eq!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{surrogate_over}").as_str()),
            Err(PartitionPathError::PartLabelTooLong)
        );

        // 36 BMP scalar values consume 36 code units despite a 108-byte
        // component.
        let bmp_max = "\u{65E5}".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert!(
            PartitionPath::try_from(format!("/dev/disk/by-partlabel/{bmp_max}").as_str()).is_ok()
        );
    }

    #[test]
    fn partition_numbers_start_at_one() {
        assert_eq!(
            PartitionNumber::try_from(0),
            Err(PartitionNumberError::Zero)
        );
        assert_eq!(PartitionNumber::try_from(1).unwrap().get(), 1);
        assert_eq!(PartitionNumber::try_from(255).unwrap().get(), 255);
    }

    #[test]
    fn byte_sizes_are_positive() {
        assert_eq!(ByteSize::try_from(0), Err(ByteSizeError::Zero));
        assert_eq!(ByteSize::try_from(1).unwrap().get(), 1);
    }

    #[test]
    fn accepts_labels_per_filesystem_kind() {
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Vfat, "ESP")
                .unwrap()
                .as_ref(),
            "ESP"
        );
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Ext4, "nixos")
                .unwrap()
                .as_ref(),
            "nixos"
        );
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Btrfs, "root fs")
                .unwrap()
                .as_ref(),
            "root fs"
        );
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Vfat, "NO NAME")
                .unwrap()
                .as_ref(),
            "NO NAME"
        );
        assert_eq!(
            PartitionLabel::try_from("nixos-root").unwrap().as_ref(),
            "nixos-root"
        );
        let exact = "a".repeat(MAX_PARTITION_LABEL_LENGTH);
        assert!(PartitionLabel::try_from(exact.as_str()).is_ok());
    }

    #[test]
    fn rejects_empty_filesystem_labels() {
        for kind in [
            FilesystemKind::Ext4,
            FilesystemKind::Btrfs,
            FilesystemKind::Vfat,
        ] {
            assert_eq!(
                FilesystemLabel::new(kind, ""),
                Err(FilesystemLabelError::Empty)
            );
        }
    }

    #[test]
    fn ext4_labels_fit_the_superblock_field() {
        let limit = FilesystemKind::Ext4.label_limit_bytes();
        assert!(FilesystemLabel::new(FilesystemKind::Ext4, &"a".repeat(limit)).is_ok());
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Ext4, &"a".repeat(limit + 1)),
            Err(FilesystemLabelError::TooLong {
                kind: FilesystemKind::Ext4,
                limit_bytes: limit,
                actual_bytes: limit + 1,
            })
        );
        // Multibyte input is measured in bytes: eight two-byte characters
        // fill the field, nine do not fit.
        let max_multibyte = "ä".repeat(limit / 2);
        assert!(FilesystemLabel::new(FilesystemKind::Ext4, &max_multibyte).is_ok());
        let over_multibyte = "ä".repeat(limit / 2 + 1);
        assert!(matches!(
            FilesystemLabel::new(FilesystemKind::Ext4, &over_multibyte),
            Err(FilesystemLabelError::TooLong { .. })
        ));
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Ext4, "bad\nlabel"),
            Err(FilesystemLabelError::InvalidCharacter {
                kind: FilesystemKind::Ext4,
                character: '\n',
            })
        );
    }

    #[test]
    fn btrfs_labels_stay_under_256_bytes_without_newlines() {
        let limit = FilesystemKind::Btrfs.label_limit_bytes();
        assert_eq!(limit, 255);

        // 255 ASCII bytes are the maximum accepted length; 256 bytes are
        // the first rejected one (mkfs.btrfs rejects strlen(label) >=
        // BTRFS_LABEL_SIZE with BTRFS_LABEL_SIZE = 256).
        let ascii_max = "a".repeat(limit);
        assert_eq!(ascii_max.len(), 255);
        assert!(FilesystemLabel::new(FilesystemKind::Btrfs, &ascii_max).is_ok());
        let ascii_over = "a".repeat(limit + 1);
        assert_eq!(ascii_over.len(), 256);
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Btrfs, &ascii_over),
            Err(FilesystemLabelError::TooLong {
                kind: FilesystemKind::Btrfs,
                limit_bytes: limit,
                actual_bytes: 256,
            })
        );

        // Multibyte input is measured in bytes: 127 two-byte characters
        // reach 254 bytes and fit just below the maximum.
        let below_max = "ä".repeat(limit / 2);
        assert_eq!(below_max.len(), 254);
        assert!(FilesystemLabel::new(FilesystemKind::Btrfs, &below_max).is_ok());

        // 127 two-byte characters plus one ASCII byte reach exactly 255
        // bytes and are still accepted.
        let multibyte_max = format!("{below_max}a");
        assert_eq!(multibyte_max.len(), 255);
        assert!(FilesystemLabel::new(FilesystemKind::Btrfs, &multibyte_max).is_ok());

        // 128 two-byte characters are the first rejected byte length:
        // 256 bytes in only 128 characters, so character counts do not
        // decide the boundary.
        let first_rejected = "ä".repeat(128);
        assert_eq!(first_rejected.len(), 256);
        assert_eq!(first_rejected.chars().count(), 128);
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Btrfs, &first_rejected),
            Err(FilesystemLabelError::TooLong {
                kind: FilesystemKind::Btrfs,
                limit_bytes: limit,
                actual_bytes: 256,
            })
        );

        // Nothing is truncated: the rejected label keeps its length.
        assert_eq!(first_rejected, "ä".repeat(128));

        // Newlines are rejected regardless of length (mkfs.btrfs(8):
        // labels must not contain newline characters).
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Btrfs, "with\nnewline"),
            Err(FilesystemLabelError::InvalidCharacter {
                kind: FilesystemKind::Btrfs,
                character: '\n',
            })
        );
    }

    #[test]
    fn vfat_labels_keep_the_dosfstools_character_and_length_rules() {
        let limit = FilesystemKind::Vfat.label_limit_bytes();
        assert!(FilesystemLabel::new(FilesystemKind::Vfat, &"a".repeat(limit)).is_ok());
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Vfat, &"a".repeat(limit + 1)),
            Err(FilesystemLabelError::TooLong {
                kind: FilesystemKind::Vfat,
                limit_bytes: limit,
                actual_bytes: limit + 1,
            })
        );
        for character in [
            '"', '*', '+', ',', '.', '/', ':', ';', '<', '=', '>', '?', '[', '\\', ']', '|',
        ] {
            let label = format!("a{character}b");
            assert_eq!(
                FilesystemLabel::new(FilesystemKind::Vfat, &label),
                Err(FilesystemLabelError::InvalidCharacter {
                    kind: FilesystemKind::Vfat,
                    character,
                }),
                "{character}"
            );
        }
        assert_eq!(
            FilesystemLabel::new(FilesystemKind::Vfat, " leading"),
            Err(FilesystemLabelError::InvalidCharacter {
                kind: FilesystemKind::Vfat,
                character: ' ',
            })
        );
        assert!(matches!(
            FilesystemLabel::new(FilesystemKind::Vfat, "bad\ncontrol"),
            Err(FilesystemLabelError::InvalidCharacter { .. })
        ));
    }

    #[test]
    fn vfat_labels_are_ascii_only_by_ein_policy() {
        // dosfstools is not the reason: mkfs.fat converts the label from
        // the locale charset to a DOS codepage (default CP850) and would
        // accept a label like "mismatché" under it, emitting only its
        // lowercase warning. Ein restricts vfat labels to ASCII
        // deliberately, so the planned label is byte-identical to the
        // on-disk label in every locale and codepage.
        assert!(matches!(
            FilesystemLabel::new(FilesystemKind::Vfat, "mismatché"),
            Err(FilesystemLabelError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            FilesystemLabel::new(FilesystemKind::Vfat, "nö"),
            Err(FilesystemLabelError::InvalidCharacter { .. })
        ));

        // The contract cuts both ways: ASCII labels stay accepted.
        assert!(FilesystemLabel::new(FilesystemKind::Vfat, "ESP").is_ok());
        assert!(FilesystemLabel::new(FilesystemKind::Vfat, "NO NAME").is_ok());
    }

    #[test]
    fn partition_labels_keep_their_own_rules() {
        assert_eq!(
            PartitionLabel::try_from("bad\nlabel"),
            Err(PartitionLabelError::ControlCharacter)
        );
        let overlong = "a".repeat(MAX_PARTITION_LABEL_LENGTH + 1);
        assert_eq!(
            PartitionLabel::try_from(overlong.as_str()),
            Err(PartitionLabelError::TooLong)
        );
        assert_eq!(
            PartitionLabel::try_from(""),
            Err(PartitionLabelError::Empty)
        );
    }

    #[test]
    fn accepts_canonical_uuids() {
        let value = "123e4567-e89b-12d3-a456-426614174000";
        assert_eq!(uuid(value).as_ref(), value);
        assert_eq!(uuid(value.to_ascii_uppercase().as_str()).as_ref(), value);
        assert_eq!(PartitionUuid::try_from(value).unwrap().as_ref(), value);
    }

    #[test]
    fn rejects_malformed_uuids() {
        assert_eq!(
            FilesystemUuid::try_from("123e4567-e89b-12d3-a456-42661417400"),
            Err(UuidError::Length)
        );
        assert_eq!(
            FilesystemUuid::try_from("123e4567Xe89b-12d3-a456-426614174000"),
            Err(UuidError::Separator)
        );
        assert_eq!(
            FilesystemUuid::try_from("123e4567-e89b-12d3-a45g-426614174000"),
            Err(UuidError::Character {
                character: 'g',
                position: 22
            })
        );
        assert_eq!(
            PartitionUuid::try_from("123e4567-e89b-12d3-a456-42661417400"),
            Err(PartitionUuidError::Form)
        );
        assert_eq!(
            PartitionUuid::try_from("123e4567-e89b-12d3-a45g-426614174000"),
            Err(PartitionUuidError::Gpt(UuidError::Character {
                character: 'g',
                position: 22
            }))
        );
    }

    #[test]
    fn partuuids_accept_gpt_and_mbr_forms() {
        let gpt = PartitionUuid::try_from("123E4567-E89B-12D3-A456-426614174000").unwrap();
        assert_eq!(gpt.as_ref(), "123e4567-e89b-12d3-a456-426614174000");
        assert_eq!(gpt.kind(), &PartitionUuidFormat::Gpt);
        assert_eq!(gpt.to_string(), "123e4567-e89b-12d3-a456-426614174000");

        // blkid formats an MBR PARTUUID as "%08x-%02x": signature then
        // partition number, both in lowercase hex. "1f" names partition
        // 31, not a decimal suffix.
        let mbr = PartitionUuid::try_from("1234abcd-01").unwrap();
        assert_eq!(mbr.as_ref(), "1234abcd-01");
        assert_eq!(
            mbr.kind(),
            &PartitionUuidFormat::Mbr {
                signature: 0x1234abcd,
                partition: 1
            }
        );
        assert_eq!(
            PartitionUuid::try_from("1234ABCD-1F").unwrap().as_ref(),
            "1234abcd-1f"
        );
        let last = PartitionUuid::try_from("ffffffff-ff").unwrap();
        assert_eq!(
            last.kind(),
            &PartitionUuidFormat::Mbr {
                signature: 0xffffffff,
                partition: 255
            }
        );
        assert_eq!(last.as_ref(), "ffffffff-ff");
    }

    #[test]
    fn partuuids_reject_zero_mbr_disk_signatures() {
        // libblkid's dos prober only sets the partition-table ID for a
        // non-zero disk signature, and blkid_partition_gen_uuid()
        // refuses a table without an ID, so a zero-signature disk
        // exports no PART_ENTRY_UUID and udev never creates a matching
        // disk/by-partuuid/ symlink. "00000000-01" and "00000000-ff"
        // are strings the supported libblkid/systemd pipeline never
        // emits, hence not domain identities.
        assert_eq!(
            PartitionUuid::try_from("00000000-01"),
            Err(PartitionUuidError::MbrSignatureZero)
        );
        assert_eq!(
            PartitionUuid::try_from("00000000-ff"),
            Err(PartitionUuidError::MbrSignatureZero)
        );
    }

    #[test]
    fn partuuids_reject_malformed_mbr_references() {
        // Partition numbers start at 1.
        assert_eq!(
            PartitionUuid::try_from("1234abcd-00"),
            Err(PartitionUuidError::MbrZero)
        );
        // Non-hex characters are reported at their position: the suffix
        // starts after the separator at position 8.
        assert_eq!(
            PartitionUuid::try_from("1234abcd-0g"),
            Err(PartitionUuidError::MbrCharacter {
                character: 'g',
                position: 10
            })
        );
        assert_eq!(
            PartitionUuid::try_from("1234567ä-01"),
            Err(PartitionUuidError::MbrCharacter {
                character: 'ä',
                position: 7
            })
        );
        // Everything else that is neither a 36-character GUID nor an
        // 11-character MBR reference is rejected as a whole.
        assert_eq!(
            PartitionUuid::try_from("1234abcd"),
            Err(PartitionUuidError::Form)
        );
        assert_eq!(
            PartitionUuid::try_from("1234abcd-012"),
            Err(PartitionUuidError::Form)
        );
        assert_eq!(
            PartitionUuid::try_from("1234abcd-1"),
            Err(PartitionUuidError::Form)
        );
        assert_eq!(
            PartitionUuid::try_from("1234abcd_01"),
            Err(PartitionUuidError::Form)
        );
    }

    #[test]
    fn partuuid_paths_and_domain_representations_agree() {
        // Every reference the path parser accepts must be representable
        // as a PartitionUuid, and vice versa; the same shapes pass both
        // validators, and the udev evidence for that policy is recorded
        // on `validate_partuuid_reference`.
        let accepted = [
            "123e4567-e89b-12d3-a456-426614174000",
            "1234abcd-01",
            "1234abcd-ff",
        ];
        for reference in accepted {
            let path = format!("/dev/disk/by-partuuid/{reference}");
            assert!(
                PartitionPath::try_from(path.as_str()).is_ok(),
                "{reference}"
            );
            assert!(PartitionUuid::try_from(reference).is_ok(), "{reference}");
        }
        let rejected = [
            "not-a-uuid",
            "00000000-01",
            "00000000-ff",
            "1234abcd-00",
            "1234abcd-0g",
            "1234abcd-012",
            "123e4567-e89b-12d3-a456-42661417400",
        ];
        for reference in rejected {
            let path = format!("/dev/disk/by-partuuid/{reference}");
            assert_eq!(
                PartitionPath::try_from(path.as_str()),
                Err(PartitionPathError::InvalidPartUuid(reference.to_owned())),
                "{reference}"
            );
            assert!(PartitionUuid::try_from(reference).is_err(), "{reference}");
        }
    }

    #[test]
    fn partuuid_paths_follow_the_standard_udev_contract() {
        // systemd's 60-persistent-storage.rules create
        // disk/by-partuuid/$env{ID_PART_ENTRY_UUID} without an
        // ID_PART_ENTRY_SCHEME gate, and libblkid exports the property
        // for GPT GUIDs and for MBR pseudo UUIDs alike, so both shapes
        // are standard symlink names: each is accepted both as a
        // /dev/disk/by-partuuid/ path and as a domain identity. A
        // zero-signature MBR name is not one of them: blkid never
        // exports the property for it, so the shared validator rejects
        // it for both (see partuuid_paths_and_domain_representations_agree).
        // The policy is recorded on `validate_partuuid_reference`.
        let references = [
            (
                "123e4567-e89b-12d3-a456-426614174000",
                PartitionUuidFormat::Gpt,
            ),
            (
                "1234abcd-01",
                PartitionUuidFormat::Mbr {
                    signature: 0x1234abcd,
                    partition: 1,
                },
            ),
            (
                "ffffffff-ff",
                PartitionUuidFormat::Mbr {
                    signature: 0xffffffff,
                    partition: 255,
                },
            ),
        ];
        for (reference, format) in references {
            let path = format!("/dev/disk/by-partuuid/{reference}");
            let parsed = PartitionPath::try_from(path.as_str())
                .unwrap_or_else(|error| panic!("{reference}: {error}"));
            assert_eq!(parsed.as_ref(), path, "{reference}");
            let identity = PartitionUuid::try_from(reference)
                .unwrap_or_else(|error| panic!("{reference}: {error}"));
            assert_eq!(identity.kind(), &format, "{reference}");
        }
    }

    #[test]
    fn partition_plan_round_trips_mbr_partuuid() {
        let plan = PartitionPlan::new(
            PartitionNumber::try_from(1).unwrap(),
            None,
            Some(PartitionUuid::try_from("1234ABCD-01").unwrap()),
            None,
            None,
        );
        let restored: PartitionPlan =
            serde_json::from_value(serde_json::to_value(&plan).unwrap()).unwrap();
        assert_eq!(restored, plan);
        assert_eq!(restored.part_uuid().unwrap().as_ref(), "1234abcd-01");
        let invalid: Result<PartitionPlan, _> = serde_json::from_value(serde_json::json!({
            "number": 1,
            "size": null,
            "partuuid": "1234abcd-00",
            "label": null,
            "filesystem": null,
        }));
        assert!(invalid.is_err());
    }

    #[test]
    fn identity_types_round_trip_through_json() {
        let device = DevicePath::try_from("/dev/disk/by-id/ata-WDC_WD40EFRX").unwrap();
        let round_tripped: DevicePath =
            serde_json::from_value(serde_json::to_value(&device).unwrap()).unwrap();
        assert_eq!(round_tripped, device);

        let partition = PartitionPath::try_from("/dev/nvme0n1p2").unwrap();
        let round_tripped: PartitionPath =
            serde_json::from_value(serde_json::to_value(&partition).unwrap()).unwrap();
        assert_eq!(round_tripped, partition);

        let part_uuid = PartitionUuid::try_from("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01").unwrap();
        let round_tripped: PartitionUuid =
            serde_json::from_value(serde_json::to_value(&part_uuid).unwrap()).unwrap();
        assert_eq!(round_tripped, part_uuid);

        let mbr_part_uuid = PartitionUuid::try_from("1234abcd-01").unwrap();
        let round_tripped: PartitionUuid =
            serde_json::from_value(serde_json::to_value(&mbr_part_uuid).unwrap()).unwrap();
        assert_eq!(round_tripped, mbr_part_uuid);

        let filesystem_uuid = uuid("123e4567-e89b-12d3-a456-426614174000");
        let round_tripped: FilesystemUuid =
            serde_json::from_value(serde_json::to_value(&filesystem_uuid).unwrap()).unwrap();
        assert_eq!(round_tripped, filesystem_uuid);

        let invalid: Result<DevicePath, _> =
            serde_json::from_value(serde_json::json!("/dev/../sda"));
        assert!(invalid.is_err());
        let invalid: Result<PartitionPath, _> =
            serde_json::from_value(serde_json::json!("/dev/sda0"));
        assert!(invalid.is_err());
        let invalid: Result<PartitionUuid, _> = serde_json::from_value(serde_json::json!("nope"));
        assert!(invalid.is_err());
    }

    #[test]
    fn partition_plan_round_trips_identity() {
        let plan = PartitionPlan::new(
            PartitionNumber::try_from(2).unwrap(),
            Some(ByteSize::try_from(2_147_483_648).unwrap()),
            Some(PartitionUuid::try_from("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01").unwrap()),
            Some(PartitionLabel::try_from("nixos-root").unwrap()),
            Some(
                PlannedFilesystem::new(
                    FilesystemKind::Ext4,
                    Some("nixos"),
                    Some(uuid("123e4567-e89b-12d3-a456-426614174000")),
                )
                .unwrap(),
            ),
        );
        let value = serde_json::to_value(&plan).unwrap();
        let restored: PartitionPlan = serde_json::from_value(value).unwrap();
        assert_eq!(restored, plan);
        assert_eq!(
            restored.part_uuid().map(AsRef::<str>::as_ref),
            Some("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01")
        );
        assert_eq!(
            restored.label().map(AsRef::<str>::as_ref),
            Some("nixos-root")
        );
        assert_eq!(
            restored
                .filesystem()
                .unwrap()
                .uuid()
                .map(AsRef::<str>::as_ref),
            Some("123e4567-e89b-12d3-a456-426614174000")
        );
        let serialized = serde_json::to_value(&plan).unwrap();
        let object = serialized.as_object().unwrap();
        assert!(object.contains_key("partuuid"));
        assert!(object.contains_key("label"));
        assert!(object.contains_key("filesystem"));
    }

    #[test]
    fn planned_filesystem_deserializes_through_kind_validation() {
        let filesystem = PlannedFilesystem::new(FilesystemKind::Vfat, Some("ESP"), None).unwrap();
        let value = serde_json::to_value(&filesystem).unwrap();
        let restored: PlannedFilesystem = serde_json::from_value(value).unwrap();
        assert_eq!(restored, filesystem);

        let overlong = serde_json::json!({
            "kind": "ext4",
            "label": "a".repeat(FilesystemKind::Ext4.label_limit_bytes() + 1),
            "uuid": null,
        });
        assert!(serde_json::from_value::<PlannedFilesystem>(overlong).is_err());
        let unknown = serde_json::json!({
            "kind": "ext4",
            "label": "nixos",
            "uuid": null,
            "extra": 1,
        });
        assert!(serde_json::from_value::<PlannedFilesystem>(unknown).is_err());
        let vfat_forbidden = serde_json::json!({
            "kind": "vfat",
            "label": "esp*",
            "uuid": null,
        });
        assert!(serde_json::from_value::<PlannedFilesystem>(vfat_forbidden).is_err());
    }

    #[test]
    fn filesystem_kinds_are_stable() {
        assert_eq!(FilesystemKind::Ext4.as_str(), "ext4");
        assert_eq!(FilesystemKind::Btrfs.as_str(), "btrfs");
        assert_eq!(FilesystemKind::Vfat.as_str(), "vfat");
    }

    #[test]
    fn plans_keep_filesystem_identity_distinct() {
        let filesystem = PlannedFilesystem::new(
            FilesystemKind::Vfat,
            Some("ESP"),
            Some(uuid("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01")),
        )
        .unwrap();
        assert_eq!(filesystem.kind(), FilesystemKind::Vfat);
        assert_eq!(filesystem.label().map(AsRef::as_ref), Some("ESP"));
        assert!(filesystem.uuid().is_some());

        let bare = PlannedFilesystem::new(FilesystemKind::Ext4, None, None).unwrap();
        assert_eq!(bare.kind(), FilesystemKind::Ext4);
        assert!(bare.label().is_none());
        assert!(bare.uuid().is_none());
    }

    #[test]
    fn rejects_empty_storage_plan() {
        let device = DevicePath::try_from("/dev/sda").unwrap();
        assert_eq!(
            StoragePreparationPlan::new(device, Vec::new()),
            Err(StoragePlanError::Empty)
        );
    }

    #[test]
    fn rejects_unordered_and_duplicate_partitions() {
        let device = DevicePath::try_from("/dev/sda").unwrap();
        let partitions = vec![
            PartitionPlan::new(
                PartitionNumber::try_from(2).unwrap(),
                None,
                None,
                None,
                None,
            ),
            PartitionPlan::new(
                PartitionNumber::try_from(1).unwrap(),
                None,
                None,
                None,
                None,
            ),
        ];
        assert_eq!(
            StoragePreparationPlan::new(device.clone(), partitions),
            Err(StoragePlanError::Unordered {
                previous: 2,
                next: 1
            })
        );

        let partitions = vec![
            PartitionPlan::new(
                PartitionNumber::try_from(1).unwrap(),
                None,
                None,
                None,
                None,
            ),
            PartitionPlan::new(
                PartitionNumber::try_from(1).unwrap(),
                None,
                None,
                None,
                None,
            ),
        ];
        assert_eq!(
            StoragePreparationPlan::new(device, partitions),
            Err(StoragePlanError::Unordered {
                previous: 1,
                next: 1
            })
        );
    }

    #[test]
    fn accepts_ordered_partitions() {
        let device = DevicePath::try_from("/dev/nvme0n1").unwrap();
        let esp = PartitionPlan::new(
            PartitionNumber::try_from(1).unwrap(),
            Some(ByteSize::try_from(1_073_741_824).unwrap()),
            None,
            None,
            Some(PlannedFilesystem::new(FilesystemKind::Vfat, Some("ESP"), None).unwrap()),
        );
        let root = PartitionPlan::new(
            PartitionNumber::try_from(2).unwrap(),
            None,
            None,
            None,
            Some(PlannedFilesystem::new(FilesystemKind::Ext4, Some("nixos"), None).unwrap()),
        );
        let plan = StoragePreparationPlan::new(device, vec![esp, root]).unwrap();
        assert_eq!(plan.device().as_ref(), "/dev/nvme0n1");
        assert_eq!(plan.partitions().len(), 2);
        assert_eq!(plan.partitions()[0].number().get(), 1);
        assert_eq!(plan.partitions()[1].number().get(), 2);
    }
}
