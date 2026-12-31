//! Windows SQLite. Existing consumers open read-only. Only the optional clipboard archive opens for update.
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::{null, null_mut};

#[link(name = "winsqlite3", kind = "raw-dylib")]
extern "system" {
    fn sqlite3_open_v2(path: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, len: c_int, st: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
    fn sqlite3_bind_int64(st: *mut c_void, i: c_int, v: i64) -> c_int;
    fn sqlite3_bind_text(st: *mut c_void, i: c_int, text: *const c_char, len: c_int, destructor: Option<unsafe extern "C" fn(*mut c_void)>) -> c_int;
    fn sqlite3_step(st: *mut c_void) -> c_int;
    fn sqlite3_column_count(st: *mut c_void) -> c_int;
    fn sqlite3_column_blob(st: *mut c_void, i: c_int) -> *const c_void;
    fn sqlite3_column_bytes(st: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_finalize(st: *mut c_void) -> c_int;
}
const READONLY: c_int = 1;
const READWRITE: c_int = 2; // deliberately no SQLITE_OPEN_CREATE

const ROW: c_int = 100;
const DONE: c_int = 101;

/// Open only as long as it is needed: a program may want to replace its file.
pub struct Db(*mut c_void);

impl Db {
    pub fn open(path: &Path) -> Option<Db> {
        Self::open_as(path, READONLY)
    }
    pub(crate) fn update_corpus(path: &Path) -> Option<Db> {
        if path.file_name()? != "corpus.db" || !path.is_file() {
            return None;
        }
        Self::open_as(path, READWRITE)
    }
    fn open_as(path: &Path, flags: c_int) -> Option<Db> {
        let path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
        // It has to be closed even when opening it failed.
        let mut db = Db(null_mut());
        let ok = unsafe { sqlite3_open_v2(path.as_ptr(), &mut db.0, flags, null()) } == 0;
        ok.then_some(db)
    }
    /// Every value as text, nothing as an empty one. `arg` stands for `?1`. `None` when the
    /// question makes no sense there, for example after an update of that program.
    pub fn rows(&self, sql: &CStr, arg: i64) -> Option<Vec<Vec<String>>> {
        self.query(sql, |st| {
            // Some existing queries have no parameter.
            unsafe { sqlite3_bind_int64(st, 1, arg) };
            true
        })
    }
    /// Keep the UTF-8 bytes alive until the statement has been finalized.
    /// The null destructor means SQLITE_STATIC.
    pub(crate) fn rows_text(&self, sql: &CStr, arg: &str) -> Option<Vec<Vec<String>>> {
        let len = c_int::try_from(arg.len()).ok()?;
        self.query(sql, |st| unsafe { sqlite3_bind_text(st, 1, arg.as_ptr().cast(), len, None) == 0 })
    }
    /// Parameters stay alive until finalize. Bound queries may also cap the size of clipboard previews.
    pub(crate) fn bound(&self, sql: &CStr, args: &[&str], budget: usize) -> Option<Vec<Vec<String>>> {
        self.run(sql, budget, |st| {
            args.iter().enumerate().all(|(i, s)| {
                let Ok(len) = c_int::try_from(s.len()) else { return false };
                unsafe { sqlite3_bind_text(st, i as c_int + 1, s.as_ptr().cast(), len, None) == 0 }
            })
        })
    }
    fn query(&self, sql: &CStr, bind: impl FnOnce(*mut c_void) -> bool) -> Option<Vec<Vec<String>>> {
        self.run(sql, usize::MAX, bind)
    }
    fn run(&self, sql: &CStr, mut budget: usize, bind: impl FnOnce(*mut c_void) -> bool) -> Option<Vec<Vec<String>>> {
        let mut st = null_mut();
        let mut out = vec![];
        unsafe {
            if sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut st, null_mut()) != 0 {
                return None;
            }
            if !bind(st) {
                sqlite3_finalize(st);
                return None;
            }
            let end = loop {
                match sqlite3_step(st) {
                    ROW => {
                        let row: Vec<_> = (0..sqlite3_column_count(st)).map(|i| text(st, i)).collect();
                        budget = budget.saturating_sub(row.iter().map(String::len).sum());
                        out.push(row);
                        if budget == 0 {
                            break DONE;
                        }
                    }
                    end => break end,
                }
            };
            sqlite3_finalize(st);
            (end == DONE).then_some(out)
        }
    }
}
impl Drop for Db {
    fn drop(&mut self) {
        unsafe { sqlite3_close(self.0) };
    }
}

unsafe fn text(st: *mut c_void, i: c_int) -> String {
    let (p, n) = (sqlite3_column_blob(st, i) as *const u8, sqlite3_column_bytes(st, i));
    if p.is_null() || n <= 0 {
        return String::new();
    }
    String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_come_as_text() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let title = "雨 ' \" ?1 %_";
        assert_eq!(db.rows_text(c"SELECT ?1, instr(?1, '%_') > 0", title).unwrap(), [[title, "1"]]);
        assert!(db.rows_text(c"SELECT 1", title).is_none());
        assert_eq!(db.rows(c"SELECT 'zażółć', ?1 + 1, NULL UNION ALL SELECT x'41', 2.5, ''", 41).unwrap(), [["zażółć", "42", ""], ["A", "2.5", ""]]);
        assert!(db.rows(c"SELECT x FROM nothing", 0).is_none());
        assert!(Db::open(Path::new(r"C:\no\such.db")).is_none());
    }
}
