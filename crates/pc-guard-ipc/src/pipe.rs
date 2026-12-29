use std::sync::Arc;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};

use crate::error::IpcError;
use crate::server::{serve_connection, RequestHandler};

pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\pc-guard";

const SID_SYSTEM: &str = "S-1-5-18";
const SID_ADMINISTRATORS: &str = "S-1-5-32-544";

pub struct NamedPipeListener {
    name: String,
    sddl: String,
    pending: Option<NamedPipeServer>,
}

impl NamedPipeListener {
    pub fn bind(name: &str) -> Result<Self, IpcError> {
        Self::bind_with_allowed_user(name, None)
    }

    pub fn bind_with_allowed_user(
        name: &str,
        allowed_user_sid: Option<&str>,
    ) -> Result<Self, IpcError> {
        let sddl = pipe_sddl(allowed_user_sid)?;
        let first = create_pipe_instance(name, true, &sddl)?;
        Ok(Self {
            name: name.to_string(),
            sddl,
            pending: Some(first),
        })
    }

    pub async fn accept(&mut self) -> Result<NamedPipeServer, IpcError> {
        let current = self.pending.take().ok_or_else(|| {
            IpcError::Protocol("listener de named pipe sem instância pendente".to_string())
        })?;
        current.connect().await?;
        // A próxima instância já fica pronta antes de devolver a conexão atual.
        let next = create_pipe_instance(&self.name, false, &self.sddl)?;
        self.pending = Some(next);
        Ok(current)
    }
}

pub async fn connect_named_pipe(name: &str) -> Result<NamedPipeClient, IpcError> {
    ClientOptions::new().open(name).map_err(IpcError::from)
}

pub async fn serve_pipe_listener<H>(
    mut listener: NamedPipeListener,
    handler: Arc<H>,
) -> Result<(), IpcError>
where
    H: RequestHandler + 'static,
{
    loop {
        let connection = listener.accept().await?;
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            if let Err(err) = serve_connection(connection, handler).await {
                tracing::debug!(error = %err, "conexão de named pipe encerrada");
            }
        });
    }
}

pub fn current_user_pipe_sddl() -> Result<String, IpcError> {
    pipe_sddl(None)
}

pub fn pipe_sddl(allowed_user_sid: Option<&str>) -> Result<String, IpcError> {
    let authorized = match allowed_user_sid {
        Some(sid) => {
            let sid = validate_individual_sid(sid)?;
            validate_user_account_sid(&sid)?;
            sid
        }
        None => validate_current_sid(&current_user_sid_string()?)?,
    };
    Ok(build_pipe_sddl(&authorized))
}

pub fn pipe_sddl_for_sids(
    current_sid: &str,
    allowed_user_sid: Option<&str>,
) -> Result<String, IpcError> {
    let current = validate_current_sid(current_sid)?;
    let authorized = match allowed_user_sid {
        Some(sid) => validate_individual_sid(sid)?,
        None => current,
    };
    Ok(build_pipe_sddl(&authorized))
}

fn validate_individual_sid(sid: &str) -> Result<String, IpcError> {
    let invalid = || IpcError::Protocol(format!("SID de usuário individual inválido: {sid}"));
    if sid != sid.trim() {
        return Err(invalid());
    }
    let parts: Vec<&str> = sid.split('-').collect();
    if parts.len() != 8
        || parts[0] != "S"
        || parts[1] != "1"
        || parts[2] != "5"
        || parts[3] != "21"
        || parts[4..]
            .iter()
            .any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(invalid());
    }
    // RIDs abaixo de 1000 são reservados para contas/grupos bem conhecidos
    // (ex.: Domain Users 513), exceto o Administrador interno (RID 500).
    let rid = parts[7].parse::<u32>().map_err(|_| invalid())?;
    if rid < 1000 && rid != 500 {
        return Err(invalid());
    }
    Ok(sid.to_string())
}

fn validate_current_sid(sid: &str) -> Result<String, IpcError> {
    if sid.eq_ignore_ascii_case(SID_SYSTEM) {
        Ok(sid.to_string())
    } else {
        validate_individual_sid(sid)
    }
}

fn validate_user_account_sid(sid: &str) -> Result<(), IpcError> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows::Win32::Security::{LookupAccountSidW, PSID, SID_NAME_USE};

    struct SidGuard(PSID);
    impl Drop for SidGuard {
        fn drop(&mut self) {
            unsafe {
                let raw = self.0;
                let _ = LocalFree(HLOCAL(raw.0));
            }
        }
    }

    let wide: Vec<u16> = sid.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut sid_ptr = PSID::default();
        ConvertStringSidToSidW(PCWSTR(wide.as_ptr()), &mut sid_ptr)
            .map_err(|err| IpcError::Protocol(format!("SID inválido '{sid}': {err}")))?;
        let _guard = SidGuard(sid_ptr);

        let mut name_len = 0u32;
        let mut domain_len = 0u32;
        let mut sid_type = SID_NAME_USE::default();

        let _ = LookupAccountSidW(
            PCWSTR::null(),
            sid_ptr,
            PWSTR::null(),
            &mut name_len,
            PWSTR::null(),
            &mut domain_len,
            &mut sid_type,
        );

        if name_len == 0 {
            return Err(IpcError::Protocol(format!(
                "SID '{sid}' não resolve para uma conta existente"
            )));
        }
        if domain_len == 0 {
            domain_len = 1;
        }

        let mut name = vec![0u16; name_len as usize];
        let mut domain = vec![0u16; domain_len as usize];

        LookupAccountSidW(
            PCWSTR::null(),
            sid_ptr,
            PWSTR(name.as_mut_ptr()),
            &mut name_len,
            PWSTR(domain.as_mut_ptr()),
            &mut domain_len,
            &mut sid_type,
        )
        .map_err(|err| {
            IpcError::Protocol(format!(
                "SID '{sid}' não resolve para uma conta existente: {err}"
            ))
        })?;

        // SID_NAME_USE::SidTypeUser == 1.
        const SID_TYPE_USER: i32 = 1;
        if sid_type.0 == SID_TYPE_USER {
            Ok(())
        } else {
            Err(IpcError::Protocol(format!(
                "SID '{sid}' não pertence a uma conta de usuário"
            )))
        }
    }
}

fn build_pipe_sddl(authorized_sid: &str) -> String {
    let mut principals: Vec<String> = vec!["SY".to_string(), "BA".to_string()];
    let principal = if authorized_sid.eq_ignore_ascii_case(SID_SYSTEM) {
        "SY".to_string()
    } else if authorized_sid.eq_ignore_ascii_case(SID_ADMINISTRATORS) {
        "BA".to_string()
    } else {
        authorized_sid.to_string()
    };
    if !principals.contains(&principal) {
        principals.push(principal);
    }

    let aces: String = principals
        .iter()
        .map(|principal| format!("(A;;GA;;;{principal})"))
        .collect();
    format!("D:P{aces}")
}

fn create_pipe_instance(name: &str, first: bool, sddl: &str) -> Result<NamedPipeServer, IpcError> {
    use std::ffi::c_void;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;

        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: Default::default(),
        };

        let mut options = ServerOptions::new();
        options.first_pipe_instance(first);
        options.reject_remote_clients(true);

        let result = options
            .create_with_security_attributes_raw(name, &mut attributes as *mut _ as *mut c_void)
            .map_err(IpcError::from);

        let _ = LocalFree(HLOCAL(descriptor.0));
        result
    }
}

fn current_user_sid_string() -> Result<String, IpcError> {
    use std::ffi::c_void;

    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct TokenGuard(HANDLE);
    impl Drop for TokenGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let _guard = TokenGuard(token);

        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            return Err(IpcError::Protocol(
                "não foi possível obter o tamanho do token do usuário".to_string(),
            ));
        }

        let mut buffer = vec![0u8; needed as usize];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        )?;

        let token_user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut sid_string = PWSTR::null();
        ConvertSidToStringSidW(token_user.User.Sid, &mut sid_string)?;

        let mut len = 0usize;
        while !sid_string.0.is_null() && *sid_string.0.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_string.0, len));
        let _ = LocalFree(HLOCAL(sid_string.0.cast()));
        Ok(sid)
    }
}
