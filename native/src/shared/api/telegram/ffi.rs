use libc::{c_char, c_double, c_int, c_void, dlclose, dlopen, dlsym, RTLD_NOW};
use std::ffi::{CStr, CString};

type CreateFn = unsafe extern "C" fn() -> *mut c_void;
type SendFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type ReceiveFn = unsafe extern "C" fn(*mut c_void, c_double) -> *const c_char;
type DestroyFn = unsafe extern "C" fn(*mut c_void);
type LogVerbosityFn = unsafe extern "C" fn(c_int);

pub struct TdClient {
    library: *mut c_void,
    handle: *mut c_void,
}

unsafe impl Send for TdClient {}
unsafe impl Sync for TdClient {}

impl TdClient {
    pub fn open(library_path: &str) -> Result<Self, String> {
        unsafe {
            let path = CString::new(library_path).map_err(|_| "invalid library path".to_owned())?;
            let library = dlopen(path.as_ptr(), RTLD_NOW);
            if library.is_null() {
                return Err("cannot load libtdjson".to_owned());
            }
            let create = dlsym(library, b"td_json_client_create\0".as_ptr().cast());
            let send = dlsym(library, b"td_json_client_send\0".as_ptr().cast());
            let receive = dlsym(library, b"td_json_client_receive\0".as_ptr().cast());
            let destroy = dlsym(library, b"td_json_client_destroy\0".as_ptr().cast());
            if create.is_null() || send.is_null() || receive.is_null() || destroy.is_null() {
                dlclose(library);
                return Err("libtdjson is missing required TDLib symbols".to_owned());
            }

            let create: CreateFn = std::mem::transmute(create);
            let handle = create();
            if handle.is_null() {
                dlclose(library);
                return Err("td_json_client_create returned null".to_owned());
            }

            let set_verbosity = dlsym(library, b"td_set_log_verbosity_level\0".as_ptr().cast());
            if !set_verbosity.is_null() {
                let set_verbosity: LogVerbosityFn = std::mem::transmute(set_verbosity);
                set_verbosity(1);
            }

            Ok(Self { library, handle })
        }
    }

    pub fn send(&self, json: &str) -> Result<(), String> {
        unsafe {
            let send_ptr = dlsym(self.library, b"td_json_client_send\0".as_ptr().cast());
            if send_ptr.is_null() {
                return Err("missing td_json_client_send".to_owned());
            }
            let send: SendFn = std::mem::transmute(send_ptr);
            let request =
                CString::new(json).map_err(|_| "request contains null byte".to_owned())?;
            send(self.handle, request.as_ptr());
            Ok(())
        }
    }

    pub fn receive(&self, timeout: f64) -> Option<String> {
        unsafe {
            let receive_ptr = dlsym(self.library, b"td_json_client_receive\0".as_ptr().cast());
            if receive_ptr.is_null() {
                return None;
            }
            let receive: ReceiveFn = std::mem::transmute(receive_ptr);
            let response = receive(self.handle, timeout);
            if response.is_null() {
                None
            } else {
                CStr::from_ptr(response).to_str().ok().map(str::to_owned)
            }
        }
    }
}

impl Drop for TdClient {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let destroy_ptr = dlsym(self.library, b"td_json_client_destroy\0".as_ptr().cast());
                if !destroy_ptr.is_null() {
                    let destroy: DestroyFn = std::mem::transmute(destroy_ptr);
                    destroy(self.handle);
                }
                dlclose(self.library);
            }
        }
    }
}
