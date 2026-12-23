use crate::shared::api::telegram::{TdClient, TelegramConfig};
use serde_json::{json, Value};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn run() -> Result<(), String> {
    let config = TelegramConfig::load()?;
    let base = data_directory();
    let db = base.join("tdlib");
    let files = base.join("tdlib-files");
    fs::create_dir_all(&db).map_err(|error| error.to_string())?;
    fs::create_dir_all(&files).map_err(|error| error.to_string())?;
    for path in [&base, &db, &files] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let key = load_or_create_key(&base.join("tdlib.key"))?;
    let library_path =
        env::var("TG_TDLIB_LIBRARY").unwrap_or_else(|_| "../lib/libtdjson.so".to_owned());
    let client = TdClient::open(&library_path)?;

    client.send(
        &json!({
            "@type": "setTdlibParameters",
            "@extra": "auth_cli_tdlib_parameters",
            "database_directory": db,
            "files_directory": files,
            "use_test_dc": config.is_test_dc(),
            "use_message_database": true,
            "use_file_database": true,
            "use_chat_info_database": true,
            "use_secret_chats": false,
            "api_id": config.api_id,
            "api_hash": config.api_hash,
            "system_language_code": "ru",
            "device_model": "Anbernic RG35XX",
            "system_version": "muOS",
            "application_version": "0.1",
            "enable_storage_optimizer": true,
            "ignore_file_names": false
        })
        .to_string(),
    )?;
    println!("TDLib started. Credentials and authentication input are hidden.");

    loop {
        if let Some(raw) = client.receive(0.25) {
            let value: Value =
                serde_json::from_str(&raw).map_err(|_| "invalid response from TDLib".to_owned())?;
            match value["@type"].as_str().unwrap_or("") {
                "updateAuthorizationState" => {
                    let state = value["authorization_state"]["@type"].as_str().unwrap_or("");
                    match state {
                        "authorizationStateWaitEncryptionKey" => {
                            client.send(
                                &json!({
                                    "@type": "checkDatabaseEncryptionKey",
                                    "@extra": "auth_cli_database_key",
                                    "encryption_key": key
                                })
                                .to_string(),
                            )?;
                        }
                        "authorizationStateWaitPhoneNumber" => {
                            let phone = read_hidden("Phone number: ")?;
                            client.send(
                                &json!({
                                    "@type": "setAuthenticationPhoneNumber",
                                    "phone_number": phone.trim(),
                                    "settings": {
                                        "@type": "phoneNumberAuthenticationSettings",
                                        "allow_flash_call": false,
                                        "allow_missed_call": false,
                                        "is_current_phone_number": false,
                                        "allow_sms_retriever_api": false,
                                        "authentication_tokens": []
                                    }
                                })
                                .to_string(),
                            )?;
                        }
                        "authorizationStateWaitCode" => {
                            let code = read_hidden("Telegram login code: ")?;
                            client.send(
                                &json!({ "@type": "checkAuthenticationCode", "code": code.trim() })
                                    .to_string(),
                            )?;
                        }
                        "authorizationStateWaitPassword" => {
                            let password = read_hidden("Telegram 2FA password: ")?;
                            client.send(
                                &json!({
                                    "@type": "checkAuthenticationPassword",
                                    "password": password
                                })
                                .to_string(),
                            )?;
                        }
                        "authorizationStateReady" => {
                            println!("Telegram authorization succeeded; session saved privately.");
                            return Ok(());
                        }
                        "authorizationStateWaitTdlibParameters" => {
                            // Parameters are sent before receiving updates, as required by TDLib.
                        }
                        "authorizationStateWaitOtherDeviceConfirmation" => {
                            return Err(
                                "QR confirmation is unavailable in CLI mode; use phone login in the app"
                                    .to_owned(),
                            );
                        }
                        "authorizationStateClosed" => {
                            return Err("TDLib closed the authorization session".to_owned());
                        }
                        "authorizationStateLoggingOut" => {
                            println!("TDLib is signing out; stop this session and restart authorization.");
                        }
                        "authorizationStateWaitRegistration" => {
                            let first = read_hidden("First name: ")?;
                            let last = read_hidden("Last name (optional): ")?;
                            client.send(
                                &json!({
                                    "@type": "registerUser",
                                    "first_name": first.trim(),
                                    "last_name": last.trim()
                                })
                                .to_string(),
                            )?;
                        }
                        _ => {}
                    }
                }
                "error" => {
                    let code = value["code"].as_i64().unwrap_or_default();
                    let request = match value["@extra"].as_str().unwrap_or("") {
                        "auth_cli_tdlib_parameters" => "initialization parameters",
                        "auth_cli_database_key" => "database key",
                        _ => "authorization request",
                    };
                    let detail = value["message"].as_str().unwrap_or("no error detail");
                    println!("TDLib rejected the {request} request (code {code}): {detail}");
                }
                _ => {}
            }
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn data_directory() -> PathBuf {
    env::var_os("TG_NATIVE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".local/share/tgmuos-native-v2")
        })
}

fn load_or_create_key(path: &Path) -> Result<String, String> {
    let parent = path
        .parent()
        .ok_or_else(|| "invalid TDLib key path".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;

    match fs::read_to_string(path) {
        Ok(key) => {
            let key = key.trim().to_owned();
            if key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                    .map_err(|error| error.to_string())?;
                return Ok(key);
            }
            return Err("TDLib key file is invalid".to_owned());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let database = parent.join("tdlib");
    if database.is_dir()
        && database
            .read_dir()
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
    {
        return Err("existing TDLib database has no key file; preserving it".to_owned());
    }

    let mut random = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut random))
        .map_err(|error| error.to_string())?;
    let key = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.write_all(key.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|error| error.to_string())?;
    Ok(key)
}

fn read_hidden(prompt: &str) -> Result<String, String> {
    if unsafe { libc::isatty(libc::STDIN_FILENO) } != 1 {
        return Err("interactive authentication requires a terminal".to_owned());
    }
    print!("{prompt}");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut old = unsafe { std::mem::zeroed::<libc::termios>() };
    let fd = libc::STDIN_FILENO;
    if unsafe { libc::tcgetattr(fd, &mut old) } != 0 {
        return Err("cannot configure terminal input".to_owned());
    }
    let mut hidden = old;
    hidden.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &hidden) } != 0 {
        return Err("cannot hide terminal input".to_owned());
    }
    let mut value = String::new();
    let result = io::stdin()
        .read_line(&mut value)
        .map_err(|error| error.to_string());
    let restore = unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &old) };
    println!();
    if restore != 0 {
        return Err("cannot restore terminal input".to_owned());
    }
    result?;
    Ok(value.trim_end_matches(['\r', '\n']).to_owned())
}
