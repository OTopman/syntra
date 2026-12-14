use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};

extern "C" {
    fn syntra_db_sqlite_free_buf(p: *mut c_void);
    fn syntra_db_sqlite_open_raw(path: *const c_char, err_buf: *mut c_char, err_cap: usize) -> i64;
    fn syntra_db_sqlite_close_raw(conn_h: i64, err_buf: *mut c_char, err_cap: usize) -> c_int;
    fn syntra_db_sqlite_exec_raw(
        conn_h: i64,
        sql: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_changes_raw(conn_h: i64, err_buf: *mut c_char, err_cap: usize) -> i64;
    fn syntra_db_sqlite_last_insert_rowid_ex_raw(
        conn_h: i64,
        out_ok: *mut c_int,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i64;
    fn syntra_db_sqlite_prepare_raw(
        conn_h: i64,
        sql: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> i64;
    fn syntra_db_sqlite_bind_int_raw(
        stmt_h: i64,
        idx: i64,
        val: i64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_bind_float_raw(
        stmt_h: i64,
        idx: i64,
        val: f64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_bind_text_raw(
        stmt_h: i64,
        idx: i64,
        val: *const c_char,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_bind_blob_raw(
        stmt_h: i64,
        idx: i64,
        data: *const u8,
        len: usize,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_bind_null_raw(
        stmt_h: i64,
        idx: i64,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> c_int;
    fn syntra_db_sqlite_step_raw(stmt_h: i64, err_buf: *mut c_char, err_cap: usize) -> i64;
    fn syntra_db_sqlite_column_count_raw(stmt_h: i64) -> i64;
    fn syntra_db_sqlite_column_name_dup_raw(stmt_h: i64, col: i64) -> *mut c_char;
    fn syntra_db_sqlite_column_type_raw(stmt_h: i64, col: i64) -> i64;
    fn syntra_db_sqlite_column_int_raw(stmt_h: i64, col: i64) -> i64;
    fn syntra_db_sqlite_column_float_raw(stmt_h: i64, col: i64) -> f64;
    fn syntra_db_sqlite_column_text_dup_raw(
        stmt_h: i64,
        col: i64,
        out_len: *mut usize,
    ) -> *mut c_char;
    fn syntra_db_sqlite_column_blob_dup_raw(stmt_h: i64, col: i64, out_len: *mut usize) -> *mut u8;
    fn syntra_db_sqlite_reset_raw(stmt_h: i64, err_buf: *mut c_char, err_cap: usize) -> c_int;
    fn syntra_db_sqlite_finalize_raw(stmt_h: i64, err_buf: *mut c_char, err_cap: usize) -> c_int;
}

fn err_str(buf: &[c_char], fallback: &str) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    if bytes.is_empty() {
        fallback.to_string()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

pub fn sqlite_open(path: &str) -> Result<i64, String> {
    let c_path = CString::new(path).map_err(|_| "SQLite path contains NUL byte".to_string())?;
    let mut err = [0 as c_char; 512];
    let h = unsafe { syntra_db_sqlite_open_raw(c_path.as_ptr(), err.as_mut_ptr(), err.len()) };
    if h < 0 {
        Err(err_str(&err, "SQLite open failed"))
    } else {
        Ok(h)
    }
}

pub fn sqlite_close(conn_h: i64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok = unsafe { syntra_db_sqlite_close_raw(conn_h, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite close failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_exec(conn_h: i64, sql: &str) -> Result<(), String> {
    let c_sql = CString::new(sql).map_err(|_| "SQLite SQL contains NUL byte".to_string())?;
    let mut err = [0 as c_char; 512];
    let ok =
        unsafe { syntra_db_sqlite_exec_raw(conn_h, c_sql.as_ptr(), err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite exec failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_changes(conn_h: i64) -> Result<i64, String> {
    let mut err = [0 as c_char; 512];
    let n = unsafe { syntra_db_sqlite_changes_raw(conn_h, err.as_mut_ptr(), err.len()) };
    if n < 0 {
        Err(err_str(&err, "SQLite changes failed"))
    } else {
        Ok(n)
    }
}

pub fn sqlite_last_insert_rowid(conn_h: i64) -> Result<i64, String> {
    let mut err = [0 as c_char; 512];
    let mut ok: c_int = 0;
    let id = unsafe {
        syntra_db_sqlite_last_insert_rowid_ex_raw(conn_h, &mut ok, err.as_mut_ptr(), err.len())
    };
    if ok == 0 {
        Err(err_str(&err, "SQLite lastInsertRowId failed"))
    } else {
        Ok(id)
    }
}

pub fn sqlite_prepare(conn_h: i64, sql: &str) -> Result<i64, String> {
    let c_sql = CString::new(sql).map_err(|_| "SQLite SQL contains NUL byte".to_string())?;
    let mut err = [0 as c_char; 512];
    let sh = unsafe {
        syntra_db_sqlite_prepare_raw(conn_h, c_sql.as_ptr(), err.as_mut_ptr(), err.len())
    };
    if sh < 0 {
        Err(err_str(&err, "SQLite prepare failed"))
    } else {
        Ok(sh)
    }
}

pub fn sqlite_bind_int(stmt_h: i64, idx: i64, val: i64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok =
        unsafe { syntra_db_sqlite_bind_int_raw(stmt_h, idx, val, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite bindInt failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_bind_float(stmt_h: i64, idx: i64, val: f64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok =
        unsafe { syntra_db_sqlite_bind_float_raw(stmt_h, idx, val, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite bindFloat failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_bind_text(stmt_h: i64, idx: i64, val: &str) -> Result<(), String> {
    let c_val = CString::new(val).map_err(|_| "SQLite text contains NUL byte".to_string())?;
    let mut err = [0 as c_char; 512];
    let ok = unsafe {
        syntra_db_sqlite_bind_text_raw(stmt_h, idx, c_val.as_ptr(), err.as_mut_ptr(), err.len())
    };
    if ok == 0 {
        Err(err_str(&err, "SQLite bindText failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_bind_blob(stmt_h: i64, idx: i64, data: &[u8]) -> Result<(), String> {
    if data.len() > 64 * 1024 * 1024 {
        return Err("SQLite bindBlob exceeds 64 MiB limit".to_string());
    }
    let mut err = [0 as c_char; 512];
    let ok = unsafe {
        syntra_db_sqlite_bind_blob_raw(
            stmt_h,
            idx,
            data.as_ptr(),
            data.len(),
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if ok == 0 {
        Err(err_str(&err, "SQLite bindBlob failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_bind_null(stmt_h: i64, idx: i64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok = unsafe { syntra_db_sqlite_bind_null_raw(stmt_h, idx, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite bindNull failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_step(stmt_h: i64) -> Result<i64, String> {
    let mut err = [0 as c_char; 512];
    let r = unsafe { syntra_db_sqlite_step_raw(stmt_h, err.as_mut_ptr(), err.len()) };
    if r < 0 {
        Err(err_str(&err, "SQLite step failed"))
    } else {
        Ok(r)
    }
}

pub fn sqlite_column_count(stmt_h: i64) -> i64 {
    unsafe { syntra_db_sqlite_column_count_raw(stmt_h) }
}

pub fn sqlite_column_name(stmt_h: i64, col: i64) -> String {
    let p = unsafe { syntra_db_sqlite_column_name_dup_raw(stmt_h, col) };
    if p.is_null() {
        String::new()
    } else {
        let out = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { syntra_db_sqlite_free_buf(p as *mut c_void) };
        out
    }
}

pub fn sqlite_column_type(stmt_h: i64, col: i64) -> i64 {
    unsafe { syntra_db_sqlite_column_type_raw(stmt_h, col) }
}

pub fn sqlite_column_int(stmt_h: i64, col: i64) -> i64 {
    unsafe { syntra_db_sqlite_column_int_raw(stmt_h, col) }
}

pub fn sqlite_column_float(stmt_h: i64, col: i64) -> f64 {
    unsafe { syntra_db_sqlite_column_float_raw(stmt_h, col) }
}

pub fn sqlite_column_text(stmt_h: i64, col: i64) -> String {
    let mut len = 0usize;
    let p = unsafe { syntra_db_sqlite_column_text_dup_raw(stmt_h, col, &mut len) };
    if p.is_null() {
        String::new()
    } else {
        let out = if len == 0 {
            String::new()
        } else {
            let slice = unsafe { std::slice::from_raw_parts(p as *const u8, len) };
            String::from_utf8_lossy(slice).into_owned()
        };
        unsafe { syntra_db_sqlite_free_buf(p as *mut c_void) };
        out
    }
}

pub fn sqlite_column_blob(stmt_h: i64, col: i64) -> Vec<u8> {
    let mut len = 0usize;
    let p = unsafe { syntra_db_sqlite_column_blob_dup_raw(stmt_h, col, &mut len) };
    if p.is_null() {
        Vec::new()
    } else {
        let out = if len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(p, len) }.to_vec()
        };
        unsafe { syntra_db_sqlite_free_buf(p as *mut c_void) };
        out
    }
}

pub fn sqlite_reset(stmt_h: i64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok = unsafe { syntra_db_sqlite_reset_raw(stmt_h, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite reset failed"))
    } else {
        Ok(())
    }
}

pub fn sqlite_finalize(stmt_h: i64) -> Result<(), String> {
    let mut err = [0 as c_char; 512];
    let ok = unsafe { syntra_db_sqlite_finalize_raw(stmt_h, err.as_mut_ptr(), err.len()) };
    if ok == 0 {
        Err(err_str(&err, "SQLite finalize failed"))
    } else {
        Ok(())
    }
}
