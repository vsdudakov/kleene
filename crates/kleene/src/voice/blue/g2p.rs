//! polyg2p, the voice's reader of words (text to phonemes, Russian and English), which is Rust built for
//! WebAssembly and published as that: its module is compiled and run here, with the four things it asks of
//! the page it was made for (an error made of a text, a text handed out, a throw, a table set up).

use std::path::{Path, PathBuf};

use wasmtime::{Caller, Engine, ExternRef, Linker, Memory, Module, Ref, Rooted, Store, Table, TypedFunc};

const GLUE: &str = "./polyg2p_bg.js";
const TABLE: &str = "__wbindgen_externrefs";

/// The reader, with its languages loaded.
pub struct Reader {
    store: Store<()>,
    memory: Memory,
    table: Table,
    this: i32,
    malloc: TypedFunc<(i32, i32), i32>,
    free: TypedFunc<(i32, i32, i32), ()>,
    drop_ref: TypedFunc<i32, ()>,
    #[allow(clippy::type_complexity)]
    add_data: TypedFunc<(i32, i32, i32, i32, i32), (i32, i32)>,
    load_lang: TypedFunc<(i32, i32, i32), (i32, i32)>,
    #[allow(clippy::type_complexity)]
    phonemize: TypedFunc<(i32, i32, i32, i32, i32), (i32, i32, i32, i32)>,
}

/// The text the module holds at `ptr` in its memory; empty when it is out of bounds.
fn text_at(caller: &mut Caller<'_, ()>, ptr: i32, len: i32) -> String {
    let Some(memory) = caller.get_export("memory").and_then(wasmtime::Extern::into_memory) else {
        return String::new();
    };
    let (from, len) = (ptr.cast_unsigned() as usize, len.cast_unsigned() as usize);
    memory.data(caller).get(from..from + len).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

/// Names polyg2p in an error of its runtime.
fn failed(e: impl std::fmt::Display) -> String {
    format!("polyg2p: {e}")
}

impl Reader {
    /// The module at `wasm`, and each language's data files, by the names polyg2p knows them by.
    ///
    /// # Errors
    /// A file that cannot be read, a module that is not polyg2p's, data it will not take.
    pub fn load(wasm: &Path, languages: &[(&str, Vec<(String, PathBuf)>)]) -> Result<Self, String> {
        let bytes = std::fs::read(wasm).map_err(|e| format!("{}: {e}", wasm.display()))?;
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).map_err(failed)?;
        let mut store = Store::new(&engine, ());
        let mut linker = Linker::<()>::new(&engine);
        let as_ref = |mut caller: Caller<'_, ()>, ptr: i32, len: i32| -> wasmtime::Result<Option<Rooted<ExternRef>>> {
            let text = text_at(&mut caller, ptr, len);
            Ok(Some(ExternRef::new(&mut caller, text)?))
        };
        linker.func_wrap(GLUE, "__wbg_Error_208446807d0d1e30", as_ref).map_err(failed)?;
        linker.func_wrap(GLUE, "__wbindgen_generic_0000000000000001", as_ref).map_err(failed)?;
        linker
            .func_wrap(
                GLUE,
                "__wbg___wbindgen_throw_4c88d8bf264fd984",
                |mut caller: Caller<'_, ()>, ptr: i32, len: i32| -> wasmtime::Result<()> {
                    Err(wasmtime::Error::msg(text_at(&mut caller, ptr, len)))
                },
            )
            .map_err(failed)?;
        linker
            .func_wrap(GLUE, "__wbindgen_init_externref_table", |mut caller: Caller<'_, ()>| {
                // (The page puts `undefined`, `null`, `true`, `false` there: nothing here reads them.)
                if let Some(table) = caller.get_export(TABLE).and_then(wasmtime::Extern::into_table) {
                    for at in [0, 1024, 1025, 1026, 1027] {
                        let _ = table.set(&mut caller, at, Ref::Extern(None));
                    }
                }
            })
            .map_err(failed)?;
        // (wasm-bindgen's start is the module's own start function: it has run by now.)
        let instance = linker.instantiate(&mut store, &module).map_err(failed)?;
        macro_rules! func {
            ($name:literal) => {
                instance.get_typed_func(&mut store, $name).map_err(|e| format!("polyg2p's `{}`: {e}", $name))?
            };
        }
        let new: TypedFunc<(), i32> = func!("polyg2p_new");
        let mut reader = Self {
            malloc: func!("__wbindgen_malloc"),
            free: func!("__wbindgen_free"),
            drop_ref: func!("__externref_table_dealloc"),
            add_data: func!("polyg2p_addData"),
            load_lang: func!("polyg2p_load"),
            phonemize: func!("polyg2p_phonemize"),
            memory: instance.get_memory(&mut store, "memory").ok_or("polyg2p has no memory")?,
            table: instance.get_table(&mut store, TABLE).ok_or("polyg2p has no table of references")?,
            this: 0,
            store,
        };
        reader.this = new.call(&mut reader.store, ()).map_err(failed)?;
        for (lang, files) in languages {
            for (name, path) in files {
                let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let (name_at, name_len) = reader.give(name.as_bytes())?;
                let (at, len) = reader.give(&bytes)?;
                let (error, is_error) = reader
                    .add_data
                    .call(&mut reader.store, (reader.this, name_at, name_len, at, len))
                    .map_err(failed)?;
                reader.check(error, is_error)?;
            }
            let (at, len) = reader.give(lang.as_bytes())?;
            let (error, is_error) = reader.load_lang.call(&mut reader.store, (reader.this, at, len)).map_err(failed)?;
            reader.check(error, is_error)?;
        }
        Ok(reader)
    }

    /// Bytes copied into the module's memory (which then owns them): where, and how many.
    fn give(&mut self, bytes: &[u8]) -> Result<(i32, i32), String> {
        let len = i32::try_from(bytes.len()).map_err(|_| "polyg2p: too much to hand over".to_string())?;
        let at = self.malloc.call(&mut self.store, (len, 1)).map_err(failed)?;
        self.memory.write(&mut self.store, at.cast_unsigned() as usize, bytes).map_err(failed)?;
        Ok((at, len))
    }

    /// The error a call left in the table of references, if it left one.
    fn check(&mut self, error: i32, is_error: i32) -> Result<(), String> {
        if is_error == 0 {
            return Ok(());
        }
        let said = match self.table.get(&mut self.store, u64::from(error.cast_unsigned())) {
            Some(Ref::Extern(Some(r))) => {
                r.data(&self.store).ok().flatten().and_then(|d| d.downcast_ref::<String>()).cloned()
            }
            _ => None,
        };
        let _ = self.drop_ref.call(&mut self.store, error);
        Err(format!("polyg2p: {}", said.unwrap_or_else(|| "it failed and did not say why".into())))
    }

    /// A text's phonemes, read as `lang` ("ru" or "en").
    ///
    /// # Errors
    /// What polyg2p says of a text it will not read.
    pub fn say(&mut self, text: &str, lang: &str) -> Result<String, String> {
        let (text_at, text_len) = self.give(text.as_bytes())?;
        let (lang_at, lang_len) = self.give(lang.as_bytes())?;
        let (at, len, error, is_error) =
            self.phonemize.call(&mut self.store, (self.this, text_at, text_len, lang_at, lang_len)).map_err(failed)?;
        self.check(error, is_error)?;
        let (from, size) = (at.cast_unsigned() as usize, len.cast_unsigned() as usize);
        let said = self
            .memory
            .data(&self.store)
            .get(from..from + size)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .ok_or("polyg2p: its answer is not in its memory")?;
        self.free.call(&mut self.store, (at, len, 1)).map_err(failed)?;
        Ok(said)
    }
}
