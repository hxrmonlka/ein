use std::fmt;

/// Whether a part of the storage inventory could be collected at all.
/// Inventory is read-only, so a missing tool or an unreadable source is
/// reported instead of guessed around.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable { reason: String },
}

impl Availability {
    pub const fn available() -> Self {
        Self::Available
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }

    pub const fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Available => None,
            Self::Unavailable { reason } => Some(reason),
        }
    }

    pub const fn status(&self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Unavailable { .. } => "unavailable",
        }
    }
}

impl fmt::Display for Availability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.status())
    }
}

/// The kind of a block device as observed by lsblk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceKind {
    Disk,
    Partition,
    Loop,
    Rom,
    Crypt,
    DeviceMapper,
    Other { name: String },
}

impl DeviceKind {
    pub fn from_lsblk_type(value: &str) -> Self {
        match value {
            "disk" => Self::Disk,
            "part" => Self::Partition,
            "loop" => Self::Loop,
            "rom" => Self::Rom,
            "crypt" => Self::Crypt,
            "dm" => Self::DeviceMapper,
            other => Self::Other {
                name: other.to_owned(),
            },
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Disk => "disk",
            Self::Partition => "partition",
            Self::Loop => "loop",
            Self::Rom => "rom",
            Self::Crypt => "crypt",
            Self::DeviceMapper => "device-mapper",
            Self::Other { name } => name,
        }
    }
}

impl fmt::Display for DeviceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One observed block device. Observations are raw inventory: identity
/// resolution, collision detection and device-reference resolution are
/// later-milestone work and are deliberately not done here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceObservation {
    name: String,
    path: Option<String>,
    kind: DeviceKind,
    size_bytes: Option<u64>,
    parent: Option<String>,
    filesystem: Option<String>,
    fs_label: Option<String>,
    fs_uuid: Option<String>,
    partition_uuid: Option<String>,
    partition_label: Option<String>,
    mountpoints: Vec<String>,
}

impl DeviceObservation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        path: Option<String>,
        kind: DeviceKind,
        size_bytes: Option<u64>,
        parent: Option<String>,
        filesystem: Option<String>,
        fs_label: Option<String>,
        fs_uuid: Option<String>,
        partition_uuid: Option<String>,
        partition_label: Option<String>,
        mountpoints: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            path,
            kind,
            size_bytes,
            parent,
            filesystem,
            fs_label,
            fs_uuid,
            partition_uuid,
            partition_label,
            mountpoints,
        }
    }

    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    pub const fn path(&self) -> Option<&String> {
        self.path.as_ref()
    }

    pub const fn kind(&self) -> &DeviceKind {
        &self.kind
    }

    pub const fn size_bytes(&self) -> Option<u64> {
        self.size_bytes
    }

    /// The parent device this observation sits on, taken from lsblk
    /// `pkname` or from the device tree lsblk reports.
    pub const fn parent(&self) -> Option<&String> {
        self.parent.as_ref()
    }

    pub const fn filesystem(&self) -> Option<&String> {
        self.filesystem.as_ref()
    }

    pub const fn fs_label(&self) -> Option<&String> {
        self.fs_label.as_ref()
    }

    pub const fn fs_uuid(&self) -> Option<&String> {
        self.fs_uuid.as_ref()
    }

    pub const fn partition_uuid(&self) -> Option<&String> {
        self.partition_uuid.as_ref()
    }

    pub const fn partition_label(&self) -> Option<&String> {
        self.partition_label.as_ref()
    }

    pub fn mountpoints(&self) -> &[String] {
        &self.mountpoints
    }
}

/// One mount entry from `/proc/self/mounts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountObservation {
    device: String,
    mountpoint: String,
    filesystem: Option<String>,
    options: Vec<String>,
}

impl MountObservation {
    pub fn new(
        device: impl Into<String>,
        mountpoint: impl Into<String>,
        filesystem: Option<String>,
        options: Vec<String>,
    ) -> Self {
        Self {
            device: device.into(),
            mountpoint: mountpoint.into(),
            filesystem,
            options,
        }
    }

    pub fn device(&self) -> &str {
        self.device.as_str()
    }

    pub fn mountpoint(&self) -> &str {
        self.mountpoint.as_str()
    }

    pub const fn filesystem(&self) -> Option<&String> {
        self.filesystem.as_ref()
    }

    pub fn options(&self) -> &[String] {
        &self.options
    }
}

/// The read-only storage inventory collected during environment
/// inspection: observed devices and current mounts, each with an
/// explicit availability so missing sources stay visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInventory {
    devices: Vec<DeviceObservation>,
    device_source: Availability,
    mounts: Vec<MountObservation>,
    mount_source: Availability,
}

impl StorageInventory {
    pub fn new(
        devices: Vec<DeviceObservation>,
        device_source: Availability,
        mounts: Vec<MountObservation>,
        mount_source: Availability,
    ) -> Self {
        Self {
            devices,
            device_source,
            mounts,
            mount_source,
        }
    }

    pub fn devices(&self) -> &[DeviceObservation] {
        &self.devices
    }

    pub const fn device_source(&self) -> &Availability {
        &self.device_source
    }

    pub fn mounts(&self) -> &[MountObservation] {
        &self.mounts
    }

    pub const fn mount_source(&self) -> &Availability {
        &self.mount_source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_reports_status_and_reason() {
        let available = Availability::available();
        assert!(available.is_available());
        assert_eq!(available.to_string(), "available");
        assert!(available.reason().is_none());

        let unavailable = Availability::unavailable("lsblk was not found");
        assert!(!unavailable.is_available());
        assert_eq!(unavailable.to_string(), "unavailable");
        assert_eq!(unavailable.reason(), Some("lsblk was not found"));
    }

    #[test]
    fn device_kinds_map_lsblk_types() {
        assert_eq!(DeviceKind::from_lsblk_type("disk"), DeviceKind::Disk);
        assert_eq!(DeviceKind::from_lsblk_type("part"), DeviceKind::Partition);
        assert_eq!(DeviceKind::from_lsblk_type("loop"), DeviceKind::Loop);
        assert_eq!(DeviceKind::from_lsblk_type("rom"), DeviceKind::Rom);
        assert_eq!(DeviceKind::from_lsblk_type("crypt"), DeviceKind::Crypt);
        assert_eq!(DeviceKind::from_lsblk_type("dm"), DeviceKind::DeviceMapper);
        assert_eq!(
            DeviceKind::from_lsblk_type("md"),
            DeviceKind::Other {
                name: "md".to_owned()
            }
        );
        assert_eq!(DeviceKind::Partition.to_string(), "partition");
    }

    #[test]
    fn device_observations_keep_every_field() {
        let device = DeviceObservation::new(
            "nvme0n1p1",
            Some("/dev/nvme0n1p1".to_owned()),
            DeviceKind::Partition,
            Some(536_870_912),
            Some("nvme0n1".to_owned()),
            Some("vfat".to_owned()),
            Some("BOOT".to_owned()),
            Some("ABCD-1234".to_owned()),
            Some("1111-2222-3333-4444".to_owned()),
            Some("ESP".to_owned()),
            vec!["/boot".to_owned()],
        );
        assert_eq!(device.name(), "nvme0n1p1");
        assert_eq!(device.path().map(String::as_str), Some("/dev/nvme0n1p1"));
        assert_eq!(device.kind(), &DeviceKind::Partition);
        assert_eq!(device.size_bytes(), Some(536_870_912));
        assert_eq!(device.parent().map(String::as_str), Some("nvme0n1"));
        assert_eq!(device.filesystem().map(String::as_str), Some("vfat"));
        assert_eq!(device.fs_label().map(String::as_str), Some("BOOT"));
        assert_eq!(device.fs_uuid().map(String::as_str), Some("ABCD-1234"));
        assert_eq!(
            device.partition_uuid().map(String::as_str),
            Some("1111-2222-3333-4444")
        );
        assert_eq!(device.partition_label().map(String::as_str), Some("ESP"));
        assert_eq!(device.mountpoints(), ["/boot"]);
    }

    #[test]
    fn mount_observations_keep_device_mountpoint_and_options() {
        let mount = MountObservation::new(
            "/dev/sda1",
            "/boot",
            Some("vfat".to_owned()),
            vec!["rw".to_owned(), "relatime".to_owned()],
        );
        assert_eq!(mount.device(), "/dev/sda1");
        assert_eq!(mount.mountpoint(), "/boot");
        assert_eq!(mount.filesystem().map(String::as_str), Some("vfat"));
        assert_eq!(mount.options(), ["rw", "relatime"]);
    }

    #[test]
    fn inventories_keep_devices_and_mounts_with_their_sources() {
        let device = DeviceObservation::new(
            "sda",
            None,
            DeviceKind::Disk,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
        );
        let mount = MountObservation::new("tmpfs", "/", Some("tmpfs".to_owned()), Vec::new());
        let inventory = StorageInventory::new(
            vec![device.clone()],
            Availability::available(),
            vec![mount.clone()],
            Availability::unavailable("unreadable"),
        );
        assert_eq!(inventory.devices(), [device]);
        assert!(inventory.device_source().is_available());
        assert_eq!(inventory.mounts(), [mount]);
        assert_eq!(inventory.mount_source().reason(), Some("unreadable"));
    }
}
