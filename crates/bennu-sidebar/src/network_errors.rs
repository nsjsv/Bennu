//! 网络位置连不上、地址写错时给人看的话。GVfs 自己的话已经是系统语言的，原样带上。

use bennu_localization::tr;
use desktop_linux::{InvalidNetworkAddress, NetworkMountError};

pub fn network_mount_error_text(error: &NetworkMountError) -> String {
    match error {
        NetworkMountError::InvalidUri { reason, .. } => invalid_address_text(reason),
        NetworkMountError::GvfsNotRunning { .. } => {
            tr!("GVfs is not running. Install gvfs, then start Bennu again.")
        }
        NetworkMountError::BackendUnavailable {
            backend, source, ..
        } => tr!("%1 may not be installed (%2)", backend, source.message()),
        NetworkMountError::LoginRequired { .. } => tr!("It needs a user name and password."),
        NetworkMountError::QuestionAsked { question, .. } => question.message.clone(),
        NetworkMountError::MountPathUnavailable { .. } => {
            tr!("It is connected, but has no folder here. gvfsd-fuse may not be running.")
        }
        NetworkMountError::NotMounted { .. } => tr!("Not connected"),
        NetworkMountError::AuthenticationFailed { source, .. }
        | NetworkMountError::MountFailed { source, .. }
        | NetworkMountError::ListingFailed { source, .. }
        | NetworkMountError::UnmountFailed { source, .. } => source.message().to_owned(),
        NetworkMountError::Runtime(error) => error.to_string(),
    }
}

fn invalid_address_text(reason: &InvalidNetworkAddress) -> String {
    match reason {
        InvalidNetworkAddress::NoScheme => {
            tr!("The address has to start with something like smb:// or sftp://")
        }
        InvalidNetworkAddress::UnknownScheme(scheme) => {
            tr!("%1:// is not a network location that can be opened", scheme)
        }
        InvalidNetworkAddress::OtherProtocol(protocol) => {
            tr!("This is not an address for %1", protocol.label())
        }
        InvalidNetworkAddress::NoHost => tr!("The address has no computer name"),
        InvalidNetworkAddress::NoShare => {
            tr!("Add the name of the shared folder: smb://computer/share")
        }
        InvalidNetworkAddress::PasswordInAddress => {
            tr!("Enter the password in its own field, not in the address")
        }
        InvalidNetworkAddress::UsernameNeeded => {
            tr!("Username is required when a password is provided")
        }
    }
}
