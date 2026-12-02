use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_LABEL_LENGTH: usize = 64;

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

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UuidError {
    #[error("UUID must have 36 characters")]
    Length,
    #[error("UUID must separate its groups with hyphens")]
    Separator,
    #[error("UUID contains invalid character {character:?} at position {position}")]
    Character { character: char, position: usize },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LabelError {
    #[error("label is empty")]
    Empty,
    #[error("label exceeds {MAX_LABEL_LENGTH} characters")]
    TooLong,
    #[error("label contains a control character")]
    ControlCharacter,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DevicePathError {
    #[error("device path must be absolute under /dev")]
    NotUnderDev,
    #[error("device path has no name under /dev")]
    EmptyName,
    #[error("device path contains invalid character {character:?} at position {position}")]
    InvalidCharacter { character: char, position: usize },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PartitionPathError {
    #[error(transparent)]
    Device(#[from] DevicePathError),
    #[error("partition path must end with the partition number")]
    MissingNumber,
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

fn validate_label(value: &str) -> Result<(), LabelError> {
    if value.is_empty() {
        return Err(LabelError::Empty);
    }
    if value.chars().count() > MAX_LABEL_LENGTH {
        return Err(LabelError::TooLong);
    }
    if value.chars().any(char::is_control) {
        return Err(LabelError::ControlCharacter);
    }
    Ok(())
}

fn validate_device_path(value: &str) -> Result<(), DevicePathError> {
    let Some(rest) = value.strip_prefix("/dev/") else {
        return Err(DevicePathError::NotUnderDev);
    };
    if rest.is_empty() {
        return Err(DevicePathError::EmptyName);
    }
    for (position, character) in value.chars().enumerate() {
        if character.is_whitespace() || character.is_control() {
            return Err(DevicePathError::InvalidCharacter {
                character,
                position,
            });
        }
    }
    Ok(())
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionPath(String);

impl PartitionPath {
    fn validate(value: &str) -> Result<(), PartitionPathError> {
        validate_device_path(value)?;
        if !value
            .chars()
            .last()
            .is_some_and(|character| character.is_ascii_digit())
        {
            return Err(PartitionPathError::MissingNumber);
        }
        Ok(())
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionUuid(String);

impl PartitionUuid {
    fn validate(value: &str) -> Result<String, UuidError> {
        validate_uuid(value)
    }
}

impl TryFrom<&str> for PartitionUuid {
    type Error = UuidError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Ok(Self(Self::validate(value)?))
    }
}

impl TryFrom<String> for PartitionUuid {
    type Error = UuidError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Ok(Self(Self::validate(&value)?))
    }
}

impl From<PartitionUuid> for String {
    fn from(value: PartitionUuid) -> Self {
        value.0
    }
}

impl AsRef<str> for PartitionUuid {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PartitionUuid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FilesystemLabel(String);

impl FilesystemLabel {
    fn validate(value: &str) -> Result<(), LabelError> {
        validate_label(value)
    }
}

impl TryFrom<&str> for FilesystemLabel {
    type Error = LabelError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for FilesystemLabel {
    type Error = LabelError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::validate(&value)?;
        Ok(Self(value))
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
    fn validate(value: &str) -> Result<(), LabelError> {
        validate_label(value)
    }
}

impl TryFrom<&str> for PartitionLabel {
    type Error = LabelError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::validate(value)?;
        Ok(Self(value.to_owned()))
    }
}

impl TryFrom<String> for PartitionLabel {
    type Error = LabelError;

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
}

impl fmt::Display for FilesystemKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedFilesystem {
    kind: FilesystemKind,
    label: Option<FilesystemLabel>,
    uuid: Option<FilesystemUuid>,
}

impl PlannedFilesystem {
    pub fn new(
        kind: FilesystemKind,
        label: Option<FilesystemLabel>,
        uuid: Option<FilesystemUuid>,
    ) -> Self {
        Self { kind, label, uuid }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartitionPlan {
    number: PartitionNumber,
    size: Option<ByteSize>,
    label: Option<PartitionLabel>,
    filesystem: Option<PlannedFilesystem>,
}

impl PartitionPlan {
    pub fn new(
        number: PartitionNumber,
        size: Option<ByteSize>,
        label: Option<PartitionLabel>,
        filesystem: Option<PlannedFilesystem>,
    ) -> Self {
        Self {
            number,
            size,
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
    }

    #[test]
    fn rejects_invalid_device_paths() {
        assert_eq!(
            DevicePath::try_from("sda"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/dev"),
            Err(DevicePathError::NotUnderDev)
        );
        assert_eq!(
            DevicePath::try_from("/dev/"),
            Err(DevicePathError::EmptyName)
        );
        assert!(matches!(
            DevicePath::try_from("/dev/sd a"),
            Err(DevicePathError::InvalidCharacter { .. })
        ));
    }

    #[test]
    fn accepts_partition_paths() {
        assert_eq!(
            PartitionPath::try_from("/dev/sda1").unwrap().as_ref(),
            "/dev/sda1"
        );
        assert_eq!(
            PartitionPath::try_from("/dev/nvme0n1p1").unwrap().as_ref(),
            "/dev/nvme0n1p1"
        );
    }

    #[test]
    fn rejects_partition_paths_without_number() {
        assert_eq!(
            PartitionPath::try_from("/dev/sda"),
            Err(PartitionPathError::MissingNumber)
        );
        assert_eq!(
            PartitionPath::try_from("/dev/sdaX"),
            Err(PartitionPathError::MissingNumber)
        );
        assert_eq!(
            PartitionPath::try_from("sda1"),
            Err(PartitionPathError::Device(DevicePathError::NotUnderDev))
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
    fn accepts_labels() {
        assert_eq!(FilesystemLabel::try_from("ESP").unwrap().as_ref(), "ESP");
        assert_eq!(
            PartitionLabel::try_from("nixos-root").unwrap().as_ref(),
            "nixos-root"
        );
        assert_eq!(
            FilesystemLabel::try_from("root fs").unwrap().as_ref(),
            "root fs"
        );
    }

    #[test]
    fn rejects_invalid_labels() {
        assert_eq!(FilesystemLabel::try_from(""), Err(LabelError::Empty));
        assert_eq!(
            PartitionLabel::try_from("bad\nlabel"),
            Err(LabelError::ControlCharacter)
        );
        let overlong = "a".repeat(MAX_LABEL_LENGTH + 1);
        assert_eq!(
            PartitionLabel::try_from(overlong.as_str()),
            Err(LabelError::TooLong)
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
            Err(UuidError::Length)
        );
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
            Some(FilesystemLabel::try_from("ESP").unwrap()),
            Some(uuid("c6d9e55b-2d3a-4a4e-9b1f-2f9d6b1f1a01")),
        );
        assert_eq!(filesystem.kind(), FilesystemKind::Vfat);
        assert_eq!(filesystem.label().map(AsRef::as_ref), Some("ESP"));
        assert!(filesystem.uuid().is_some());

        let bare = PlannedFilesystem::new(FilesystemKind::Ext4, None, None);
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
            PartitionPlan::new(PartitionNumber::try_from(2).unwrap(), None, None, None),
            PartitionPlan::new(PartitionNumber::try_from(1).unwrap(), None, None, None),
        ];
        assert_eq!(
            StoragePreparationPlan::new(device.clone(), partitions),
            Err(StoragePlanError::Unordered {
                previous: 2,
                next: 1
            })
        );

        let partitions = vec![
            PartitionPlan::new(PartitionNumber::try_from(1).unwrap(), None, None, None),
            PartitionPlan::new(PartitionNumber::try_from(1).unwrap(), None, None, None),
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
            Some(PlannedFilesystem::new(
                FilesystemKind::Vfat,
                Some(FilesystemLabel::try_from("ESP").unwrap()),
                None,
            )),
        );
        let root = PartitionPlan::new(
            PartitionNumber::try_from(2).unwrap(),
            None,
            None,
            Some(PlannedFilesystem::new(
                FilesystemKind::Ext4,
                Some(FilesystemLabel::try_from("nixos").unwrap()),
                None,
            )),
        );
        let plan = StoragePreparationPlan::new(device, vec![esp, root]).unwrap();
        assert_eq!(plan.device().as_ref(), "/dev/nvme0n1");
        assert_eq!(plan.partitions().len(), 2);
        assert_eq!(plan.partitions()[0].number().get(), 1);
        assert_eq!(plan.partitions()[1].number().get(), 2);
    }
}
