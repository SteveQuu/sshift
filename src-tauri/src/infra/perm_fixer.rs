use std::path::Path;

use crate::error::AppResult;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub fn check_ssh_dir_permission(ssh_dir: &Path) -> (bool, String) {
    if !ssh_dir.exists() {
        return (true, "not created".to_string());
    }
    #[cfg(unix)]
    {
        match std::fs::metadata(ssh_dir) {
            Ok(meta) => {
                let mode = meta.permissions().mode() & 0o777;
                let ok = (mode & 0o077) == 0 && (mode & 0o500) == 0o500;
                (ok, format!("{mode:04o}"))
            }
            Err(_) => (false, "unknown".to_string()),
        }
    }
    #[cfg(target_os = "windows")]
    {
        let (ok, mode, _) = check_windows_path_acl(ssh_dir);
        (ok, mode)
    }
    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        (true, "ACL".to_string())
    }
}

pub fn check_key_permission(key_path: &Path) -> (bool, String, String) {
    if !key_path.exists() {
        return (false, "missing".to_string(), "File not found".to_string());
    }
    #[cfg(unix)]
    {
        match std::fs::metadata(key_path) {
            Ok(meta) => {
                let mode = meta.permissions().mode() & 0o777;
                // OpenSSH requires no group or world read/write/exec bits on private keys.
                let ok = (mode & 0o077) == 0 && (mode & 0o400) != 0;
                let detail = if ok {
                    format!("Owner-only ({mode:04o})")
                } else {
                    format!("Too open ({mode:04o}), expected 0600")
                };
                (ok, format!("{mode:04o}"), detail)
            }
            Err(e) => (false, "unknown".to_string(), e.to_string()),
        }
    }
    #[cfg(target_os = "windows")]
    {
        check_windows_path_acl(key_path)
    }
    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        (true, "ok".to_string(), "OK".to_string())
    }
}

pub fn set_file_mode(path: &Path, strict_600: bool) -> AppResult<()> {
    #[cfg(unix)]
    {
        let mode = if strict_600 { 0o600 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(target_os = "windows")]
    {
        if strict_600 {
            apply_windows_owner_only_acl(path)?;
        }
    }
    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        let _ = (path, strict_600);
    }
    Ok(())
}

pub fn fix_ssh_dir_permission(ssh_dir: &Path) -> AppResult<()> {
    if !ssh_dir.exists() {
        std::fs::create_dir_all(ssh_dir)?;
    }
    #[cfg(unix)]
    {
        std::fs::set_permissions(ssh_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(target_os = "windows")]
    {
        apply_windows_owner_only_acl(ssh_dir)?;
    }
    Ok(())
}

pub fn fix_key_permission(ssh_dir: &Path, key_path: &Path) -> AppResult<()> {
    fix_ssh_dir_permission(ssh_dir)?;
    set_file_mode(key_path, true)?;

    // Also normalize companion .pub / .PUB to 0644 on Unix if it exists (non-symlink)
    #[cfg(unix)]
    {
        let mut pub_candidates = Vec::new();
        let mut pub_os = key_path.as_os_str().to_os_string();
        pub_os.push(".pub");
        pub_candidates.push(std::path::PathBuf::from(pub_os));

        if let (Some(parent), Some(fname)) = (key_path.parent(), key_path.file_name()) {
            let expected_low = format!("{}.pub", fname.to_string_lossy().to_lowercase());
            if let Ok(rd) = std::fs::read_dir(parent) {
                for entry in rd.flatten() {
                    let ename = entry.file_name().to_string_lossy().to_string();
                    if ename.to_lowercase() == expected_low {
                        let p = entry.path();
                        if !pub_candidates.contains(&p) {
                            pub_candidates.push(p);
                        }
                    }
                }
            }
        }

        for pub_path in pub_candidates {
            if let Ok(meta) = std::fs::symlink_metadata(&pub_path) {
                if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                    let _ = std::fs::set_permissions(
                        &pub_path,
                        std::fs::Permissions::from_mode(0o644),
                    );
                }
            }
        }
    }
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowsAcePrincipal {
    CurrentUser,
    System,
    Administrators,
    Other,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowsAceSummary {
    pub is_allow: bool,
    pub is_deny: bool,
    pub inherited: bool,
    pub principal: WindowsAcePrincipal,
}

/// Evaluate a Windows DACL against Win32-OpenSSH strict ownership rules using SID-based
/// principal categories (immune to Windows locale/language and OEM codepage differences):
/// - Must have a present, protected (non-inheriting) DACL with at least one ACE
/// - Must contain no inherited ACEs
/// - Must not grant access to any principal outside `{CurrentUser, SYSTEM, Administrators}`
/// - Must grant `CurrentUser` access and must not deny `CurrentUser`
#[cfg(any(target_os = "windows", test))]
pub(crate) fn evaluate_windows_dacl(
    dacl_present: bool,
    dacl_protected: bool,
    aces: &[WindowsAceSummary],
) -> bool {
    if !dacl_present || !dacl_protected || aces.is_empty() {
        return false;
    }
    let mut owner_allowed = false;
    for ace in aces {
        if ace.inherited {
            return false;
        }
        if ace.is_deny && ace.principal == WindowsAcePrincipal::CurrentUser {
            return false;
        }
        if ace.is_allow {
            match ace.principal {
                WindowsAcePrincipal::CurrentUser => owner_allowed = true,
                WindowsAcePrincipal::System | WindowsAcePrincipal::Administrators => {}
                WindowsAcePrincipal::Other => return false,
            }
        }
    }
    owner_allowed
}

#[cfg(target_os = "windows")]
mod win_acl {
    use super::{evaluate_windows_dacl, WindowsAcePrincipal, WindowsAceSummary};
    use crate::error::{AppError, AppResult};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: u32 = 1;
    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
    const SE_DACL_PROTECTED: u16 = 0x1000;
    const ACL_SIZE_INFORMATION_CLASS: u32 = 2;
    const ACL_REVISION: u32 = 2;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_DENIED_ACE_TYPE: u8 = 1;
    const OBJECT_INHERIT_ACE: u32 = 0x01;
    const CONTAINER_INHERIT_ACE: u32 = 0x02;
    const INHERITED_ACE: u8 = 0x10;
    const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
    const WIN_LOCAL_SYSTEM_SID: u32 = 22;
    const WIN_BUILTIN_ADMINISTRATORS_SID: u32 = 26;
    const SECURITY_MAX_SID_SIZE: usize = 68;
    const ERROR_SUCCESS: u32 = 0;

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        _attributes: u32,
    }

    #[repr(C)]
    struct TokenUser {
        user: SidAndAttributes,
    }

    #[repr(C)]
    struct AclSizeInformation {
        ace_count: u32,
        _acl_bytes_in_use: u32,
        _acl_bytes_free: u32,
    }

    #[repr(C)]
    struct AceHeader {
        ace_type: u8,
        ace_flags: u8,
        _ace_size: u16,
    }

    #[repr(C)]
    struct AccessAllowedAce {
        _header: AceHeader,
        _mask: u32,
        sid_start: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(
            process_handle: *mut c_void,
            desired_access: u32,
            token_handle: *mut *mut c_void,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: *mut c_void,
            token_information_class: u32,
            token_information: *mut c_void,
            token_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn CreateWellKnownSid(
            well_known_sid_type: u32,
            domain_sid: *mut c_void,
            p_sid: *mut c_void,
            cb_sid: *mut u32,
        ) -> i32;
        fn EqualSid(p_sid1: *mut c_void, p_sid2: *mut c_void) -> i32;
        fn GetLengthSid(p_sid: *mut c_void) -> u32;
        fn CopySid(
            n_destination_sid_length: u32,
            p_destination_sid: *mut c_void,
            p_source_sid: *mut c_void,
        ) -> i32;
        fn IsValidSid(p_sid: *mut c_void) -> i32;
        fn GetNamedSecurityInfoW(
            p_object_name: *const u16,
            object_type: u32,
            security_info: u32,
            ppsid_owner: *mut *mut c_void,
            ppsid_group: *mut *mut c_void,
            pp_dacl: *mut *mut c_void,
            pp_sacl: *mut *mut c_void,
            pp_security_descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetNamedSecurityInfoW(
            p_object_name: *mut u16,
            object_type: u32,
            security_info: u32,
            psid_owner: *mut c_void,
            psid_group: *mut c_void,
            p_dacl: *mut c_void,
            p_sacl: *mut c_void,
        ) -> u32;
        fn GetSecurityDescriptorControl(
            p_security_descriptor: *mut c_void,
            p_control: *mut u16,
            lpdw_revision: *mut u32,
        ) -> i32;
        fn GetAclInformation(
            p_acl: *mut c_void,
            p_acl_information: *mut c_void,
            n_acl_information_length: u32,
            dw_acl_information_class: u32,
        ) -> i32;
        fn GetAce(
            p_acl: *mut c_void,
            dw_ace_index: u32,
            p_ace: *mut *mut c_void,
        ) -> i32;
        fn InitializeAcl(
            p_acl: *mut c_void,
            n_acl_length: u32,
            dw_acl_revision: u32,
        ) -> i32;
        fn AddAccessAllowedAceEx(
            p_acl: *mut c_void,
            dw_acl_revision: u32,
            ace_flags: u32,
            access_mask: u32,
            p_sid: *mut c_void,
        ) -> i32;
    }

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct LocalFreeGuard(*mut c_void);
    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    struct OwnedSid {
        // 8-byte aligned owned buffer holding an independent copy of the SID (non-self-referential).
        buf: Vec<u64>,
    }

    impl OwnedSid {
        fn as_mut_ptr(&mut self) -> *mut c_void {
            self.buf.as_mut_ptr() as *mut c_void
        }
    }

    fn current_user_sid() -> Result<OwnedSid, String> {
        let mut token: *mut c_void = std::ptr::null_mut();
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
        if ok == 0 || token.is_null() {
            return Err(format!("OpenProcessToken failed (err={})", unsafe {
                GetLastError()
            }));
        }
        let _guard = HandleGuard(token);

        let mut needed: u32 = 0;
        unsafe {
            GetTokenInformation(token, TOKEN_USER_CLASS, std::ptr::null_mut(), 0, &mut needed);
        }
        if needed == 0 {
            return Err(format!("GetTokenInformation size failed (err={})", unsafe {
                GetLastError()
            }));
        }
        // Use Vec<u64> for 8-byte alignment required by TokenUser (*mut c_void on x86_64/aarch64).
        let qwords = (needed as usize).div_ceil(8).max(8);
        let mut token_buf = vec![0u64; qwords];
        let ok2 = unsafe {
            GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                token_buf.as_mut_ptr() as *mut c_void,
                (qwords * 8) as u32,
                &mut needed,
            )
        };
        if ok2 == 0 {
            return Err(format!("GetTokenInformation failed (err={})", unsafe {
                GetLastError()
            }));
        }
        let tu = unsafe { &*(token_buf.as_ptr() as *const TokenUser) };
        if tu.user.sid.is_null() || unsafe { IsValidSid(tu.user.sid) } == 0 {
            return Err("Current process token returned invalid user SID".to_string());
        }
        let sid_len = unsafe { GetLengthSid(tu.user.sid) } as usize;
        if sid_len == 0 || sid_len > SECURITY_MAX_SID_SIZE {
            return Err(format!("Unexpected user SID length: {sid_len}"));
        }
        let mut sid_buf = vec![0u64; sid_len.div_ceil(8).max(1)];
        let copied = unsafe {
            CopySid(
                (sid_buf.len() * 8) as u32,
                sid_buf.as_mut_ptr() as *mut c_void,
                tu.user.sid,
            )
        };
        if copied == 0 {
            return Err(format!("CopySid failed (err={})", unsafe {
                GetLastError()
            }));
        }
        Ok(OwnedSid { buf: sid_buf })
    }

    fn well_known_sid(sid_type: u32) -> Option<Vec<u64>> {
        let mut buf = vec![0u64; SECURITY_MAX_SID_SIZE.div_ceil(8)];
        let mut cb = (buf.len() * 8) as u32;
        let ok = unsafe {
            CreateWellKnownSid(
                sid_type,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut c_void,
                &mut cb,
            )
        };
        (ok != 0).then_some(buf)
    }

    fn to_wide_null(path: &Path) -> Vec<u16> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        wide
    }

    pub fn check_path_acl(target: &Path) -> (bool, String, String) {
        let mut user_sid = match current_user_sid() {
            Ok(s) => s,
            Err(e) => {
                return (
                    false,
                    "ACL (unverified)".to_string(),
                    format!("Unable to resolve current Windows user SID: {e}"),
                );
            }
        };
        let mut system_sid = well_known_sid(WIN_LOCAL_SYSTEM_SID);
        let mut admins_sid = well_known_sid(WIN_BUILTIN_ADMINISTRATORS_SID);

        let wide = to_wide_null(target);
        let mut dacl: *mut c_void = std::ptr::null_mut();
        let mut sd: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if rc != ERROR_SUCCESS {
            return (
                false,
                "ACL (unverified)".to_string(),
                format!("GetNamedSecurityInfoW failed with error code {rc}"),
            );
        }
        let _sd_guard = LocalFreeGuard(sd);

        let mut control: u16 = 0;
        let mut revision: u32 = 0;
        let dacl_protected = if unsafe {
            GetSecurityDescriptorControl(sd, &mut control, &mut revision)
        } != 0
        {
            (control & SE_DACL_PROTECTED) != 0
        } else {
            false
        };

        if dacl.is_null() {
            return (
                false,
                "Inherited/Open ACL".to_string(),
                "File has an unrestricted (NULL) DACL; click Fix to restrict to current owner"
                    .to_string(),
            );
        }

        let mut size_info = AclSizeInformation {
            ace_count: 0,
            _acl_bytes_in_use: 0,
            _acl_bytes_free: 0,
        };
        let info_ok = unsafe {
            GetAclInformation(
                dacl,
                (&mut size_info as *mut AclSizeInformation) as *mut c_void,
                std::mem::size_of::<AclSizeInformation>() as u32,
                ACL_SIZE_INFORMATION_CLASS,
            )
        };
        if info_ok == 0 {
            return (
                false,
                "ACL (unverified)".to_string(),
                format!("GetAclInformation failed (err={})", unsafe {
                    GetLastError()
                }),
            );
        }

        let mut summaries = Vec::with_capacity(size_info.ace_count as usize);
        for idx in 0..size_info.ace_count {
            let mut ace_ptr: *mut c_void = std::ptr::null_mut();
            if unsafe { GetAce(dacl, idx, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
                continue;
            }
            let header = unsafe { &*(ace_ptr as *const AceHeader) };
            let inherited = (header.ace_flags & INHERITED_ACE) != 0;
            let is_allow = header.ace_type == ACCESS_ALLOWED_ACE_TYPE;
            let is_deny = header.ace_type == ACCESS_DENIED_ACE_TYPE;
            let principal = if is_allow || is_deny {
                let ace = unsafe { &*(ace_ptr as *const AccessAllowedAce) };
                let sid_ptr = (&ace.sid_start as *const u32) as *mut c_void;
                if unsafe { EqualSid(sid_ptr, user_sid.as_mut_ptr()) } != 0 {
                    WindowsAcePrincipal::CurrentUser
                } else if system_sid.as_mut().is_some_and(|s| unsafe {
                    EqualSid(sid_ptr, s.as_mut_ptr() as *mut c_void) != 0
                }) {
                    WindowsAcePrincipal::System
                } else if admins_sid.as_mut().is_some_and(|s| unsafe {
                    EqualSid(sid_ptr, s.as_mut_ptr() as *mut c_void) != 0
                }) {
                    WindowsAcePrincipal::Administrators
                } else {
                    WindowsAcePrincipal::Other
                }
            } else {
                WindowsAcePrincipal::Other
            };
            summaries.push(WindowsAceSummary {
                is_allow,
                is_deny,
                inherited,
                principal,
            });
        }

        if evaluate_windows_dacl(true, dacl_protected, &summaries) {
            (
                true,
                "Restricted ACL".to_string(),
                "Owner-restricted ACL".to_string(),
            )
        } else {
            (
                false,
                "Inherited/Open ACL".to_string(),
                "Contains inherited or non-owner permissions; click Fix to tighten ACL"
                    .to_string(),
            )
        }
    }

    pub fn apply_owner_only_acl(target: &Path) -> AppResult<()> {
        let mut user_sid = current_user_sid().map_err(|detail| AppError::CommandFailed {
            cmd: "SetNamedSecurityInfoW".to_string(),
            detail,
        })?;
        let sid_len = unsafe { GetLengthSid(user_sid.as_mut_ptr()) } as usize;
        // Allocate 8-byte aligned buffer for ACL header + 1 ACCESS_ALLOWED_ACE + headroom
        let acl_bytes = (32 + sid_len + 7) & !7;
        let mut acl_buf = vec![0u64; acl_bytes / 8];
        let acl_ptr = acl_buf.as_mut_ptr() as *mut c_void;

        if unsafe { InitializeAcl(acl_ptr, acl_bytes as u32, ACL_REVISION) } == 0 {
            return Err(AppError::CommandFailed {
                cmd: "InitializeAcl".to_string(),
                detail: format!("Win32 error {}", unsafe { GetLastError() }),
            });
        }
        let ace_flags = if target.is_dir() {
            OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
        } else {
            0
        };
        if unsafe {
            AddAccessAllowedAceEx(
                acl_ptr,
                ACL_REVISION,
                ace_flags,
                FILE_ALL_ACCESS,
                user_sid.as_mut_ptr(),
            )
        } == 0
        {
            return Err(AppError::CommandFailed {
                cmd: "AddAccessAllowedAceEx".to_string(),
                detail: format!("Win32 error {}", unsafe { GetLastError() }),
            });
        }

        let mut wide = to_wide_null(target);
        let rc = unsafe {
            SetNamedSecurityInfoW(
                wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                acl_ptr,
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(AppError::CommandFailed {
                cmd: "SetNamedSecurityInfoW".to_string(),
                detail: format!("Failed to set owner-only ACL (Win32 error {rc})"),
            });
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn check_windows_path_acl(target: &Path) -> (bool, String, String) {
    win_acl::check_path_acl(target)
}

#[cfg(target_os = "windows")]
fn apply_windows_owner_only_acl(target: &Path) -> AppResult<()> {
    win_acl::apply_owner_only_acl(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_windows_dacl_strictly_by_sid_categories() {
        let owner_only = vec![WindowsAceSummary {
            is_allow: true,
            is_deny: false,
            inherited: false,
            principal: WindowsAcePrincipal::CurrentUser,
        }];
        assert!(evaluate_windows_dacl(true, true, &owner_only));
        // Unprotected DACL (inheritance enabled) fails
        assert!(!evaluate_windows_dacl(true, false, &owner_only));
        // Null/missing DACL fails
        assert!(!evaluate_windows_dacl(false, true, &owner_only));
        // Empty DACL fails
        assert!(!evaluate_windows_dacl(true, true, &[]));

        // Owner + SYSTEM + Administrators without inheritance is valid for Win32-OpenSSH
        let with_sys_admin = vec![
            WindowsAceSummary {
                is_allow: true,
                is_deny: false,
                inherited: false,
                principal: WindowsAcePrincipal::CurrentUser,
            },
            WindowsAceSummary {
                is_allow: true,
                is_deny: false,
                inherited: false,
                principal: WindowsAcePrincipal::System,
            },
            WindowsAceSummary {
                is_allow: true,
                is_deny: false,
                inherited: false,
                principal: WindowsAcePrincipal::Administrators,
            },
        ];
        assert!(evaluate_windows_dacl(true, true, &with_sys_admin));

        // Inherited ACE fails
        let inherited_owner = vec![WindowsAceSummary {
            is_allow: true,
            is_deny: false,
            inherited: true,
            principal: WindowsAcePrincipal::CurrentUser,
        }];
        assert!(!evaluate_windows_dacl(true, true, &inherited_owner));

        // Explicit ACE for any other user / Everyone / localized group fails
        let with_other = vec![
            WindowsAceSummary {
                is_allow: true,
                is_deny: false,
                inherited: false,
                principal: WindowsAcePrincipal::CurrentUser,
            },
            WindowsAceSummary {
                is_allow: true,
                is_deny: false,
                inherited: false,
                principal: WindowsAcePrincipal::Other,
            },
        ];
        assert!(!evaluate_windows_dacl(true, true, &with_other));
    }

    #[cfg(unix)]
    #[test]
    fn checks_and_fixes_unix_ssh_dir_key_and_pub_permissions_without_following_symlinks() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::TempDir::new().unwrap();
        let ssh_dir = tmp.path().join(".ssh");

        // Missing ~/.ssh dir reports ok ("not created")
        let (ok_missing, mode_missing) = check_ssh_dir_permission(&ssh_dir);
        assert!(ok_missing);
        assert_eq!(mode_missing, "not created");

        // Missing key reports not-ok ("missing")
        let key_path = ssh_dir.join("id_ed25519_test");
        let (key_ok_missing, key_mode_missing, _) = check_key_permission(&key_path);
        assert!(!key_ok_missing);
        assert_eq!(key_mode_missing, "missing");

        // Too-open ~/.ssh (0755) fails check and gets tightened to 0700
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (ok_open_dir, mode_open_dir) = check_ssh_dir_permission(&ssh_dir);
        assert!(!ok_open_dir);
        assert_eq!(mode_open_dir, "0755");

        fix_ssh_dir_permission(&ssh_dir).unwrap();
        let (ok_fixed_dir, mode_fixed_dir) = check_ssh_dir_permission(&ssh_dir);
        assert!(ok_fixed_dir);
        assert_eq!(mode_fixed_dir, "0700");

        // Too-open private key (0644) fails check; fix_key_permission tightens key -> 0600,
        // ~/.ssh -> 0700, and regular .pub -> 0644
        std::fs::set_permissions(&ssh_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&key_path, "dummy-key-placeholder").unwrap();
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let pub_path = ssh_dir.join("id_ed25519_test.pub");
        std::fs::write(&pub_path, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5 test@example.com\n").unwrap();
        std::fs::set_permissions(&pub_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let (ok_open_key, mode_open_key, _) = check_key_permission(&key_path);
        assert!(!ok_open_key);
        assert_eq!(mode_open_key, "0644");

        fix_key_permission(&ssh_dir, &key_path).unwrap();
        let (ok_dir_after, mode_dir_after) = check_ssh_dir_permission(&ssh_dir);
        assert!(ok_dir_after);
        assert_eq!(mode_dir_after, "0700");
        let (ok_key_after, mode_key_after, _) = check_key_permission(&key_path);
        assert!(ok_key_after);
        assert_eq!(mode_key_after, "0600");
        let pub_mode = std::fs::metadata(&pub_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(pub_mode, 0o644);

        // Symlinked companion .pub MUST NOT be followed or chmodded
        let outside_secret = tmp.path().join("outside.txt");
        std::fs::write(&outside_secret, "keep-strict").unwrap();
        std::fs::set_permissions(&outside_secret, std::fs::Permissions::from_mode(0o600)).unwrap();

        let sym_key = ssh_dir.join("id_ed25519_sym");
        std::fs::write(&sym_key, "dummy-key-placeholder").unwrap();
        std::fs::set_permissions(&sym_key, std::fs::Permissions::from_mode(0o644)).unwrap();
        let sym_pub = ssh_dir.join("id_ed25519_sym.pub");
        std::os::unix::fs::symlink(&outside_secret, &sym_pub).unwrap();

        fix_key_permission(&ssh_dir, &sym_key).unwrap();
        assert_eq!(
            std::fs::metadata(&sym_key).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Outside target remained 0600 (not loosened to 0644 via symlink!)
        assert_eq!(
            std::fs::metadata(&outside_secret).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // set_file_mode toggles between 0600 and 0644
        set_file_mode(&sym_key, false).unwrap();
        assert_eq!(
            std::fs::metadata(&sym_key).unwrap().permissions().mode() & 0o777,
            0o644
        );
        set_file_mode(&sym_key, true).unwrap();
        assert_eq!(
            std::fs::metadata(&sym_key).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
