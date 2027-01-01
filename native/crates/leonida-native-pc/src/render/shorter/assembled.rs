//! Puts the listing of a program (`dxc -dumpbin`) together again and has it signed, with the libraries that lie beside the compiler. For what its source cannot
//! say: `build.rs` has this file in for that, and the tests for what they write into a program (`told.rs`). So it needs nothing but the standard library.
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(library: *mut c_void, name: *const u8) -> *mut c_void;
}

/// The library's own folder is looked through for those it needs.
const BESIDE_IT: u32 = 8;
const UTF_8: u32 = 65001;

/// A class or an interface, by its parts as they are written.
#[repr(C)]
struct Id(u32, u16, u16, [u8; 8]);

/// Something of the compiler's.
struct Object(*mut c_void);

impl Object {
    fn of(library: &Path, class: &Id, interface: &Id) -> Result<Self, String> {
        let name: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
        let mut made = std::ptr::null_mut();
        // SAFETY: the library stays loaded; its one function makes objects by class and interface.
        let said = unsafe {
            let there = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), BESIDE_IT);
            let create = if there.is_null() { there } else { GetProcAddress(there, c"DxcCreateInstance".as_ptr().cast()) };
            if create.is_null() {
                return Err(format!("{}: {}", library.display(), std::io::Error::last_os_error()));
            }
            let create: unsafe extern "system" fn(*const Id, *const Id, *mut *mut c_void) -> i32 = std::mem::transmute(create);
            create(class, interface, &mut made)
        };
        if said < 0 || made.is_null() { Err(format!("{}: {said:#x}", library.display())) } else { Ok(Self(made)) }
    }

    /// Method `at` of it.
    ///
    /// # Safety
    /// `T` is what that method is.
    unsafe fn method<T: Copy>(&self, at: usize) -> T {
        // SAFETY: an object begins with the address of its methods' list; the caller knows the method.
        unsafe { std::mem::transmute_copy(&*(*self.0.cast::<*const *const c_void>()).add(at)) }
    }

    /// The bytes of a blob.
    fn bytes(&self) -> Vec<u8> {
        // SAFETY: `GetBufferPointer` and `GetBufferSize` of a blob, which lives for as long as it is read.
        unsafe {
            let from = self.method::<unsafe extern "system" fn(*mut c_void) -> *const u8>(3)(self.0);
            let long = self.method::<unsafe extern "system" fn(*mut c_void) -> usize>(4)(self.0);
            if long == 0 { Vec::new() } else { std::slice::from_raw_parts(from, long).to_vec() }
        }
    }

    /// What came of an operation, or what it says went wrong.
    fn result(&self) -> Result<Self, String> {
        type Get = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        let (mut status, mut made) = (0, std::ptr::null_mut());
        // SAFETY: `GetStatus`, `GetResult` and `GetErrorBuffer` of an operation's result.
        let got = unsafe {
            self.method::<unsafe extern "system" fn(*mut c_void, *mut i32) -> i32>(3)(self.0, &mut status);
            self.method::<Get>(if status < 0 { 5 } else { 4 })(self.0, &mut made)
        };
        if got < 0 || made.is_null() {
            return Err(format!("{status:#x}, {got:#x}"));
        }
        let made = Self(made);
        if status < 0 { Err(String::from_utf8_lossy(&made.bytes()).into_owned()) } else { Ok(made) }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: `Release` of an object of ours.
        unsafe { self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

/// The program `text` is the listing of. `dxc`: where the compiler is.
pub fn assembled(dxc: &Path, text: &str) -> Result<Vec<u8>, String> {
    let (compiler, signer) = (dxc.with_file_name("dxcompiler.dll"), dxc.with_file_name("dxil.dll"));
    let library = Object::of(&compiler, &Id(0x6245_d6af, 0x66e0, 0x48fd, [0x80, 0xb4, 0x4d, 0x27, 0x17, 0x96, 0x74, 0x8c]), &Id(0xe520_4dc7, 0xd18c, 0x4c3c, [0xbd, 0xfb, 0x85, 0x16, 0x73, 0x98, 0x0f, 0xe7]))?;
    let assembler = Object::of(&compiler, &Id(0xd728_db68, 0xf903, 0x4f80, [0x94, 0xcd, 0xdc, 0xcf, 0x76, 0xec, 0x71, 0x51]), &Id(0x091f_7a26, 0x1c1f, 0x4948, [0x90, 0x4b, 0xe6, 0xe3, 0xa8, 0xa7, 0x71, 0xd5]))?;
    let validator = Object::of(&signer, &Id(0x8ca3_e215, 0xf728, 0x4cf3, [0x8c, 0xdd, 0x88, 0xaf, 0x91, 0x75, 0x87, 0xa1]), &Id(0xa6e8_2bd2, 0x1fd7, 0x4826, [0x98, 0x11, 0x28, 0x57, 0xe7, 0x97, 0xf4, 0x9a]))?;
    type Takes = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32;
    let some = |said: i32, made: *mut c_void| if said < 0 || made.is_null() { Err(format!("{said:#x}")) } else { Ok(Object(made)) };
    let (mut source, mut put, mut looked) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: `CreateBlobWithEncodingFromPinned` (the text outlives the blob), `AssembleToContainer` and `Validate`, which signs in place.
    unsafe {
        let said = library.method::<unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut *mut c_void) -> i32>(6)(library.0, text.as_ptr().cast(), text.len() as u32, UTF_8, &mut source);
        let source = some(said, source)?;
        let said = assembler.method::<Takes>(3)(assembler.0, source.0, &mut put);
        let program = some(said, put)?.result()?;
        let said = validator.method::<unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut *mut c_void) -> i32>(3)(validator.0, program.0, 1, &mut looked);
        some(said, looked)?.result()?;
        Ok(program.bytes())
    }
}
