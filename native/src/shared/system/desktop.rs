use crate::shared::system::input::Input;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem;
use std::ptr;

const SDL_INIT_VIDEO: u32 = 0x20;
const SDL_WINDOW_SHOWN: u32 = 0x04;
const SDL_WINDOW_RESIZABLE: u32 = 0x20;
const SDL_QUIT: u32 = 0x100;
const SDL_KEYDOWN: u32 = 0x300;
const SDL_TEXTINPUT: u32 = 0x303;
const SDL_MOUSEMOTION: u32 = 0x400;
const SDL_MOUSEBUTTONDOWN: u32 = 0x401;

type Init = unsafe extern "C" fn(u32) -> c_int;
type CreateWindow =
    unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, c_int, u32) -> *mut c_void;
type GetWindowSurface = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type CreateSurfaceFrom = unsafe extern "C" fn(
    *mut c_void,
    c_int,
    c_int,
    c_int,
    c_int,
    u32,
    u32,
    u32,
    u32,
) -> *mut c_void;
type BlitScaled = unsafe extern "C" fn(*mut c_void, *const Rect, *mut c_void, *mut Rect) -> c_int;
type UpdateWindowSurface = unsafe extern "C" fn(*mut c_void) -> c_int;
type FreeSurface = unsafe extern "C" fn(*mut c_void);
type PollEvent = unsafe extern "C" fn(*mut Event) -> c_int;
type StartTextInput = unsafe extern "C" fn();
type DestroyWindow = unsafe extern "C" fn(*mut c_void);
type Quit = unsafe extern "C" fn();

#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
}

#[repr(C, align(8))]
struct Event([u8; 56]);

pub struct Sdl {
    library: *mut c_void,
    window: *mut c_void,
    create_surface_from: CreateSurfaceFrom,
    get_window_surface: GetWindowSurface,
    blit_scaled: BlitScaled,
    update_window_surface: UpdateWindowSurface,
    free_surface: FreeSurface,
    poll_event: PollEvent,
    destroy_window: DestroyWindow,
    quit: Quit,
}

impl Sdl {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let library = libc::dlopen(
                b"libSDL2-2.0.so.0\0".as_ptr().cast(),
                libc::RTLD_NOW | libc::RTLD_LOCAL,
            );
            if library.is_null() {
                return Err("SDL2 runtime library was not found".to_owned());
            }
            let init: Init = load_symbol(library, b"SDL_Init\0")?;
            let create_window: CreateWindow = load_symbol(library, b"SDL_CreateWindow\0")?;
            let get_window_surface: GetWindowSurface =
                load_symbol(library, b"SDL_GetWindowSurface\0")?;
            let create_surface_from: CreateSurfaceFrom =
                load_symbol(library, b"SDL_CreateRGBSurfaceFrom\0")?;
            let blit_scaled: BlitScaled = load_symbol(library, b"SDL_UpperBlitScaled\0")?;
            let update_window_surface: UpdateWindowSurface =
                load_symbol(library, b"SDL_UpdateWindowSurface\0")?;
            let free_surface: FreeSurface = load_symbol(library, b"SDL_FreeSurface\0")?;
            let poll_event: PollEvent = load_symbol(library, b"SDL_PollEvent\0")?;
            let start_text_input: StartTextInput = load_symbol(library, b"SDL_StartTextInput\0")?;
            let destroy_window: DestroyWindow = load_symbol(library, b"SDL_DestroyWindow\0")?;
            let quit: Quit = load_symbol(library, b"SDL_Quit\0")?;
            if init(SDL_INIT_VIDEO) != 0 {
                return Err(sdl_error(library));
            }
            let title = CString::new("TGmuOS Native — PC Preview").unwrap();
            let window = create_window(
                title.as_ptr(),
                0x2fff0000_u32 as i32,
                0x2fff0000_u32 as i32,
                960,
                720,
                SDL_WINDOW_SHOWN | SDL_WINDOW_RESIZABLE,
            );
            if window.is_null() {
                quit();
                return Err(sdl_error(library));
            }
            start_text_input();
            Ok(Self {
                library,
                window,
                create_surface_from,
                get_window_surface,
                blit_scaled,
                update_window_surface,
                free_surface,
                poll_event,
                destroy_window,
                quit,
            })
        }
    }

    pub fn poll_input(&mut self, input: &mut Input) -> bool {
        let mut event = Event([0; 56]);
        let mut keep_running = true;
        unsafe {
            while (self.poll_event)(&mut event) != 0 {
                let kind = u32::from_ne_bytes(event.0[0..4].try_into().unwrap());
                match kind {
                    SDL_QUIT => keep_running = false,
                    SDL_KEYDOWN => {
                        let key = i32::from_ne_bytes(event.0[20..24].try_into().unwrap());
                        match key {
                            1073741906 => input.up = true,
                            1073741905 => input.down = true,
                            1073741904 => input.left = true,
                            1073741903 => input.right = true,
                            13 => {
                                input.select = true;
                                input.send = true;
                            }
                            27 => input.back = true,
                            8 => input.backspace = true,
                            9 => input.toggle_fullscreen_mode = true,
                            1073741882 => input.toggle_diagnostics = true,
                            1073741883 => input.settings = true,
                            1073741884 => input.chat_menu = true,
                            _ => {}
                        }
                    }
                    SDL_TEXTINPUT => {
                        let bytes = &event.0[12..44];
                        let length = bytes
                            .iter()
                            .position(|byte| *byte == 0)
                            .unwrap_or(bytes.len());
                        input
                            .text
                            .push_str(&String::from_utf8_lossy(&bytes[..length]));
                    }
                    SDL_MOUSEMOTION => {
                        let x = i32::from_ne_bytes(event.0[20..24].try_into().unwrap());
                        let y = i32::from_ne_bytes(event.0[24..28].try_into().unwrap());
                        input.mouse_position = (x as f32, y as f32);
                    }
                    SDL_MOUSEBUTTONDOWN => {
                        let x = i32::from_ne_bytes(event.0[20..24].try_into().unwrap());
                        let y = i32::from_ne_bytes(event.0[24..28].try_into().unwrap());
                        input.mouse_position = (x as f32, y as f32);
                        input.mouse_pressed = true;
                    }
                    _ => {}
                }
            }
        }
        keep_running
    }

    pub fn present(&mut self, pixels: &mut [u8]) -> Result<(), String> {
        unsafe {
            let source = (self.create_surface_from)(
                pixels.as_mut_ptr().cast(),
                640,
                480,
                32,
                640 * 4,
                0x000000ff,
                0x0000ff00,
                0x00ff0000,
                0xff000000,
            );
            if source.is_null() {
                return Err(sdl_error(self.library));
            }
            let destination = (self.get_window_surface)(self.window);
            if destination.is_null() {
                (self.free_surface)(source);
                return Err(sdl_error(self.library));
            }
            let blit_result = (self.blit_scaled)(source, ptr::null(), destination, ptr::null_mut());
            (self.free_surface)(source);
            if blit_result != 0 || (self.update_window_surface)(self.window) != 0 {
                return Err(sdl_error(self.library));
            }
        }
        Ok(())
    }
}

unsafe fn load_symbol<T: Copy>(library: *mut c_void, name: &'static [u8]) -> Result<T, String> {
    let symbol = libc::dlsym(library, name.as_ptr().cast());
    if symbol.is_null() {
        return Err(format!(
            "missing SDL2 symbol {}",
            CStr::from_bytes_with_nul(name).unwrap().to_string_lossy()
        ));
    }
    Ok(mem::transmute_copy(&symbol))
}

unsafe fn sdl_error(library: *mut c_void) -> String {
    let get_error: unsafe extern "C" fn() -> *const c_char =
        load_symbol(library, b"SDL_GetError\0").unwrap();
    let error = get_error();
    if error.is_null() {
        "SDL2 operation failed".to_owned()
    } else {
        CStr::from_ptr(error).to_string_lossy().into_owned()
    }
}

impl Drop for Sdl {
    fn drop(&mut self) {
        unsafe {
            (self.destroy_window)(self.window);
            (self.quit)();
            libc::dlclose(self.library);
        }
    }
}
