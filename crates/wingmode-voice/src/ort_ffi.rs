//! Minimal safe wrapper over the ONNX Runtime C API already statically linked by `sherpa-onnx`.
//!
//! Field indices come from `microsoft/onnxruntime` v1.22.0 `onnxruntime_c_api.h` (`struct OrtApi`,
//! all within 0..=100, unchanged since ORT 1.0). Verified against ORT 1.28.2 (`GetApi(17..=24)`).

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr;

use crate::{Result, err};

const ORT_API_VERSION: u32 = 17;
const ORT_LOGGING_LEVEL_ERROR: i32 = 3;
const ORT_ENABLE_ALL: i32 = 99;
const ORT_DEVICE_ALLOCATOR: i32 = 1;
const ORT_MEM_TYPE_DEFAULT: i32 = 0;

const ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: i32 = 1;
const ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64: i32 = 7;

#[repr(C)]
struct OrtApiBase {
    get_api: extern "C" fn(version: u32) -> *const *const c_void,
    _get_version_string: extern "C" fn() -> *const c_char,
}

enum OrtEnv {}
enum OrtStatus {}
enum OrtMemoryInfo {}
enum OrtSession {}
enum OrtSessionOptions {}
enum OrtRunOptions {}
enum OrtValue {}
enum OrtTensorTypeAndShapeInfo {}

unsafe extern "C" {
    fn OrtGetApiBase() -> *const OrtApiBase;
}

type FnGetErrorMessage = unsafe extern "C" fn(*const OrtStatus) -> *const c_char;
type FnCreateEnv = unsafe extern "C" fn(i32, *const c_char, *mut *mut OrtEnv) -> *mut OrtStatus;
#[cfg(windows)]
type OrtPathChar = u16;
#[cfg(not(windows))]
type OrtPathChar = c_char;
type FnCreateSession = unsafe extern "C" fn(
    *const OrtEnv,
    *const OrtPathChar,
    *const OrtSessionOptions,
    *mut *mut OrtSession,
) -> *mut OrtStatus;
type FnRun = unsafe extern "C" fn(
    *mut OrtSession,
    *const OrtRunOptions,
    *const *const c_char,
    *const *const OrtValue,
    usize,
    *const *const c_char,
    usize,
    *mut *mut OrtValue,
) -> *mut OrtStatus;
type FnCreateSessionOptions = unsafe extern "C" fn(*mut *mut OrtSessionOptions) -> *mut OrtStatus;
type FnSetGraphOpt = unsafe extern "C" fn(*mut OrtSessionOptions, i32) -> *mut OrtStatus;
type FnSetThreads = unsafe extern "C" fn(*mut OrtSessionOptions, i32) -> *mut OrtStatus;
type FnCreateTensorWithData = unsafe extern "C" fn(
    *const OrtMemoryInfo,
    *mut c_void,
    usize,
    *const i64,
    usize,
    i32,
    *mut *mut OrtValue,
) -> *mut OrtStatus;
type FnGetTensorMutableData =
    unsafe extern "C" fn(*mut OrtValue, *mut *mut c_void) -> *mut OrtStatus;
type FnGetDimensionsCount =
    unsafe extern "C" fn(*const OrtTensorTypeAndShapeInfo, *mut usize) -> *mut OrtStatus;
type FnGetDimensions =
    unsafe extern "C" fn(*const OrtTensorTypeAndShapeInfo, *mut i64, usize) -> *mut OrtStatus;
type FnGetShapeElemCount =
    unsafe extern "C" fn(*const OrtTensorTypeAndShapeInfo, *mut usize) -> *mut OrtStatus;
type FnGetTensorTypeAndShape =
    unsafe extern "C" fn(*const OrtValue, *mut *mut OrtTensorTypeAndShapeInfo) -> *mut OrtStatus;
type FnCreateCpuMemoryInfo =
    unsafe extern "C" fn(i32, i32, *mut *mut OrtMemoryInfo) -> *mut OrtStatus;
type FnRelease<T> = unsafe extern "C" fn(*mut T);

#[derive(Clone, Copy)]
struct Api {
    table: *const *const c_void,
}

// SAFETY: OrtApi function pointer table is immutable for the life of the process.
unsafe impl Send for Api {}
// SAFETY: OrtApi function pointer table is immutable for the life of the process.
unsafe impl Sync for Api {}

impl Api {
    fn get() -> Result<Self> {
        // SAFETY: statically linked ONNX Runtime exposes OrtGetApiBase().
        let base = unsafe { OrtGetApiBase() };
        if base.is_null() {
            return Err(err("ONNX Runtime is unavailable."));
        }
        // SAFETY: `base` was checked non-null and `get_api` is the first slot of `OrtApiBase`.
        let table = unsafe { ((*base).get_api)(ORT_API_VERSION) };
        if table.is_null() {
            return Err(err("ONNX Runtime API v17 is unavailable."));
        }
        Ok(Self { table })
    }

    unsafe fn slot<T: Copy>(self, idx: usize) -> T {
        // SAFETY: callers pass indices verified against ORT v17 `struct OrtApi` (0..=100).
        unsafe {
            let fp = *self.table.add(idx);
            std::mem::transmute_copy(&fp)
        }
    }

    unsafe fn check(self, status: *mut OrtStatus) -> Result<()> {
        if status.is_null() {
            return Ok(());
        }
        // SAFETY: `status` is non-null and owned by this call; freed via `ReleaseStatus`.
        unsafe {
            let msg_fn: FnGetErrorMessage = self.slot(2);
            let rel_fn: FnRelease<OrtStatus> = self.slot(93);
            let ptr = msg_fn(status);
            let msg = if ptr.is_null() {
                "ONNX Runtime error".to_string()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            };
            rel_fn(status);
            Err(err(msg))
        }
    }
}

pub struct Env {
    api: Api,
    raw: *mut OrtEnv,
    mem: *mut OrtMemoryInfo,
}

// SAFETY: OrtEnv and CPU OrtMemoryInfo are documented thread-safe in ORT C API.
unsafe impl Send for Env {}
// SAFETY: OrtEnv and CPU OrtMemoryInfo are documented thread-safe in ORT C API.
unsafe impl Sync for Env {}

impl Env {
    pub fn new(id: &str) -> Result<Self> {
        let api = Api::get()?;
        let cid = CString::new(id).map_err(|_| err("Invalid ORT env id."))?;
        let mut raw = ptr::null_mut();
        let mut mem = ptr::null_mut();
        unsafe {
            let create_env: FnCreateEnv = api.slot(3);
            api.check(create_env(ORT_LOGGING_LEVEL_ERROR, cid.as_ptr(), &mut raw))?;
            let create_mem: FnCreateCpuMemoryInfo = api.slot(69);
            if let Err(e) = api.check(create_mem(
                ORT_DEVICE_ALLOCATOR,
                ORT_MEM_TYPE_DEFAULT,
                &mut mem,
            )) {
                let rel_env: FnRelease<OrtEnv> = api.slot(92);
                rel_env(raw);
                return Err(e);
            }
        }
        Ok(Self { api, raw, mem })
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        unsafe {
            if !self.mem.is_null() {
                let rel_mem: FnRelease<OrtMemoryInfo> = self.api.slot(94);
                rel_mem(self.mem);
            }
            if !self.raw.is_null() {
                let rel_env: FnRelease<OrtEnv> = self.api.slot(92);
                rel_env(self.raw);
            }
        }
    }
}

pub struct Session {
    api: Api,
    raw: *mut OrtSession,
    mem: *mut OrtMemoryInfo,
}

// SAFETY: OrtSession::Run is thread-safe for concurrent inference with distinct tensors.
unsafe impl Send for Session {}
// SAFETY: OrtSession::Run is thread-safe for concurrent inference with distinct tensors.
unsafe impl Sync for Session {}

impl Session {
    pub fn load(env: &Env, path: &Path, threads: i32) -> Result<Self> {
        let api = env.api;
        let mut opts = ptr::null_mut();
        let mut raw = ptr::null_mut();
        let wide_path = encode_path(path)?;
        unsafe {
            let create_opts: FnCreateSessionOptions = api.slot(10);
            api.check(create_opts(&mut opts))?;
            let set_opt: FnSetGraphOpt = api.slot(23);
            let set_intra: FnSetThreads = api.slot(24);
            let set_inter: FnSetThreads = api.slot(25);
            let rel_opts: FnRelease<OrtSessionOptions> = api.slot(100);
            let setup = (|| {
                api.check(set_opt(opts, ORT_ENABLE_ALL))?;
                api.check(set_intra(opts, threads.max(1)))?;
                api.check(set_inter(opts, 1))?;
                let create_sess: FnCreateSession = api.slot(7);
                api.check(create_sess(env.raw, wide_path.as_ptr(), opts, &mut raw))
            })();
            rel_opts(opts);
            setup?;
        }
        Ok(Self {
            api,
            raw,
            mem: env.mem,
        })
    }

    pub fn run<'a>(
        &self,
        inputs: &[(&str, Input<'a>)],
        output_names: &[&str],
    ) -> Result<Vec<Tensor>> {
        let api = self.api;
        let in_cnames: Vec<CString> = inputs
            .iter()
            .map(|(n, _)| CString::new(*n).map_err(|_| err("Invalid ORT input name.")))
            .collect::<Result<_>>()?;
        let out_cnames: Vec<CString> = output_names
            .iter()
            .map(|n| CString::new(*n).map_err(|_| err("Invalid ORT output name.")))
            .collect::<Result<_>>()?;
        let in_name_ptrs: Vec<*const c_char> = in_cnames.iter().map(|s| s.as_ptr()).collect();
        let out_name_ptrs: Vec<*const c_char> = out_cnames.iter().map(|s| s.as_ptr()).collect();

        let mut in_vals: Vec<*mut OrtValue> = Vec::with_capacity(inputs.len());
        let rel_val: FnRelease<OrtValue> = unsafe { api.slot(96) };

        let result = (|| {
            for (_, inp) in inputs {
                let mut val = ptr::null_mut();
                let (ptr, bytes, shape, ty) = match inp {
                    Input::F32(data, shape) => (
                        data.as_ptr() as *mut c_void,
                        std::mem::size_of_val(*data),
                        shape.as_slice(),
                        ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                    ),
                    Input::I64(data, shape) => (
                        data.as_ptr() as *mut c_void,
                        std::mem::size_of_val(*data),
                        shape.as_slice(),
                        ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64,
                    ),
                };
                unsafe {
                    let create_t: FnCreateTensorWithData = api.slot(49);
                    api.check(create_t(
                        self.mem,
                        ptr,
                        bytes,
                        shape.as_ptr(),
                        shape.len(),
                        ty,
                        &mut val,
                    ))?;
                }
                in_vals.push(val);
            }

            let mut out_vals: Vec<*mut OrtValue> = vec![ptr::null_mut(); output_names.len()];
            let in_const: Vec<*const OrtValue> = in_vals.iter().map(|&p| p as *const _).collect();
            let run_res = unsafe {
                let run_fn: FnRun = api.slot(9);
                api.check(run_fn(
                    self.raw,
                    ptr::null(),
                    in_name_ptrs.as_ptr(),
                    in_const.as_ptr(),
                    in_const.len(),
                    out_name_ptrs.as_ptr(),
                    out_name_ptrs.len(),
                    out_vals.as_mut_ptr(),
                ))
            };
            let mut tensors = Vec::with_capacity(out_vals.len());
            let extract_res = run_res.and_then(|()| {
                for &ov in &out_vals {
                    tensors.push(unsafe { read_f32_tensor(api, ov)? });
                }
                Ok(tensors)
            });
            for ov in out_vals {
                if !ov.is_null() {
                    unsafe { rel_val(ov) };
                }
            }
            extract_res
        })();

        for iv in in_vals {
            if !iv.is_null() {
                unsafe { rel_val(iv) };
            }
        }
        result
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let rel_sess: FnRelease<OrtSession> = self.api.slot(95);
                rel_sess(self.raw);
            }
        }
    }
}

pub enum Input<'a> {
    F32(&'a [f32], Vec<i64>),
    I64(&'a [i64], Vec<i64>),
}

pub struct Tensor {
    pub data: Vec<f32>,
    pub shape: Vec<i64>,
}

unsafe fn read_f32_tensor(api: Api, val: *mut OrtValue) -> Result<Tensor> {
    unsafe {
        let mut info = ptr::null_mut();
        let get_info: FnGetTensorTypeAndShape = api.slot(65);
        api.check(get_info(val, &mut info))?;
        let rel_info: FnRelease<OrtTensorTypeAndShapeInfo> = api.slot(99);
        let res = (|| {
            let mut rank = 0usize;
            let get_rank: FnGetDimensionsCount = api.slot(61);
            api.check(get_rank(info, &mut rank))?;
            let mut shape = vec![0i64; rank];
            let get_dims: FnGetDimensions = api.slot(62);
            api.check(get_dims(info, shape.as_mut_ptr(), rank))?;
            let mut count = 0usize;
            let get_count: FnGetShapeElemCount = api.slot(64);
            api.check(get_count(info, &mut count))?;
            let mut raw = ptr::null_mut();
            let get_data: FnGetTensorMutableData = api.slot(51);
            api.check(get_data(val, &mut raw))?;
            let slice = if count == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(raw as *const f32, count)
            };
            Ok(Tensor {
                data: slice.to_vec(),
                shape,
            })
        })();
        rel_info(info);
        res
    }
}

#[cfg(windows)]
fn encode_path(path: &Path) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    Ok(path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect())
}

#[cfg(not(windows))]
fn encode_path(path: &Path) -> Result<Vec<c_char>> {
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| err("Invalid model path."))?;
    Ok(c.into_bytes_with_nul()
        .into_iter()
        .map(|b| b as c_char)
        .collect())
}
