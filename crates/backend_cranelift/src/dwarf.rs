use cranelift_codegen::ir::SourceLoc;
use cranelift_module::FuncId;
use cranelift_object::ObjectProduct;
use gimli::write::{
    Address, AttributeValue, DwarfUnit, EndianVec, LineProgram, LineString, Sections, Writer,
};
use gimli::{constants, Encoding, Format, LineEncoding, RunTimeEndian, SectionId};
use object::write::{Relocation, SymbolId};
use object::{BinaryFormat, RelocationEncoding, RelocationFlags, RelocationKind, SectionKind};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct DebugSourceInfo {
    pub file_name: String,
    pub directory: String,
    pub source: String,
    /// Optional per-function `(file_name, source_text)` mapping for multi-file/imported functions.
    /// When empty, all functions whose spans fall within `source` map to `file_name`.
    pub function_sources: HashMap<String, (String, String)>,
}

pub(crate) struct CompiledFuncDebug {
    pub name: String,
    pub file_name: String,
    pub fid: FuncId,
    pub code_len: u64,
    pub srclocs: Vec<(u32, SourceLoc)>,
}

pub(crate) fn compute_line_starts(src: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in src.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

pub(crate) fn offset_to_line_1based(line_starts: &[usize], offset: usize) -> u32 {
    let line_idx = match line_starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    (line_idx + 1) as u32
}

#[derive(Clone)]
struct PendingReloc {
    offset: u64,
    size: u8,
    kind: PendingRelocKind,
    addend: i64,
}

#[derive(Clone)]
enum PendingRelocKind {
    Symbol(usize),
    Section(SectionId),
}

#[derive(Clone)]
struct DebugSectionWriter {
    buf: EndianVec<RunTimeEndian>,
    relocs: Vec<PendingReloc>,
}

impl DebugSectionWriter {
    fn new(endian: RunTimeEndian) -> Self {
        Self {
            buf: EndianVec::new(endian),
            relocs: Vec::new(),
        }
    }
}

impl Writer for DebugSectionWriter {
    type Endian = RunTimeEndian;

    fn endian(&self) -> Self::Endian {
        self.buf.endian()
    }

    fn len(&self) -> usize {
        self.buf.len()
    }

    fn write(&mut self, bytes: &[u8]) -> gimli::write::Result<()> {
        self.buf.write(bytes)
    }

    fn write_at(&mut self, offset: usize, bytes: &[u8]) -> gimli::write::Result<()> {
        self.buf.write_at(offset, bytes)
    }

    fn write_address(&mut self, address: Address, size: u8) -> gimli::write::Result<()> {
        match address {
            Address::Constant(val) => self.write_udata(val, size),
            Address::Symbol { symbol, addend } => {
                let offset = self.len() as u64;
                self.relocs.push(PendingReloc {
                    offset,
                    size,
                    kind: PendingRelocKind::Symbol(symbol),
                    addend,
                });
                self.write_udata(0, size)
            }
        }
    }

    fn write_offset(
        &mut self,
        val: usize,
        section: SectionId,
        size: u8,
    ) -> gimli::write::Result<()> {
        let offset = self.len() as u64;
        self.relocs.push(PendingReloc {
            offset,
            size,
            kind: PendingRelocKind::Section(section),
            addend: val as i64,
        });
        self.write_udata(0, size)
    }

    fn write_offset_at(
        &mut self,
        offset: usize,
        val: usize,
        section: SectionId,
        size: u8,
    ) -> gimli::write::Result<()> {
        self.relocs.push(PendingReloc {
            offset: offset as u64,
            size,
            kind: PendingRelocKind::Section(section),
            addend: val as i64,
        });
        self.write_udata_at(offset, 0, size)
    }
}

fn format_debug_section_name(format: BinaryFormat, id: SectionId) -> (Vec<u8>, Vec<u8>) {
    match format {
        BinaryFormat::MachO => {
            let mut sec_name = id.name().to_string();
            if let Some(stripped) = sec_name.strip_prefix('.') {
                sec_name = format!("__{stripped}");
            }
            if sec_name.len() > 16 {
                sec_name.truncate(16);
            }
            (b"__DWARF".to_vec(), sec_name.into_bytes())
        }
        _ => (Vec::new(), id.name().as_bytes().to_vec()),
    }
}

pub(crate) fn emit_dwarf_sections(
    product: &mut ObjectProduct,
    ptr_bytes: u8,
    is_little_endian: bool,
    debug_info: &DebugSourceInfo,
    compiled_funcs: &[CompiledFuncDebug],
) -> Result<(), String> {
    let endian = if is_little_endian {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    let encoding = Encoding {
        format: Format::Dwarf32,
        version: 4,
        address_size: ptr_bytes,
    };

    let mut dwarf = DwarfUnit::new(encoding);
    dwarf.unit.line_program = LineProgram::new(
        encoding,
        LineEncoding::default(),
        LineString::String(debug_info.directory.as_bytes().to_vec()),
        None,
        LineString::String(debug_info.file_name.as_bytes().to_vec()),
        None,
    );

    let root_id = dwarf.unit.root();
    {
        let root = dwarf.unit.get_mut(root_id);
        root.set(
            constants::DW_AT_producer,
            AttributeValue::String(b"syntra".to_vec()),
        );
        root.set(
            constants::DW_AT_language,
            AttributeValue::Language(constants::DW_LANG_C),
        );
        root.set(
            constants::DW_AT_name,
            AttributeValue::String(debug_info.file_name.as_bytes().to_vec()),
        );
        root.set(
            constants::DW_AT_comp_dir,
            AttributeValue::String(debug_info.directory.as_bytes().to_vec()),
        );
        root.set(constants::DW_AT_stmt_list, AttributeValue::LineProgramRef);
    }

    let dir_id = dwarf.unit.line_program.default_directory();
    let default_file_id = dwarf.unit.line_program.add_file(
        LineString::String(debug_info.file_name.as_bytes().to_vec()),
        dir_id,
        None,
    );
    let mut file_ids: HashMap<String, gimli::write::FileId> = HashMap::new();
    file_ids.insert(debug_info.file_name.clone(), default_file_id);

    let mut sym_lookup: Vec<SymbolId> = Vec::with_capacity(compiled_funcs.len());
    for (idx, func) in compiled_funcs.iter().enumerate() {
        if func.code_len == 0 {
            continue;
        }
        let file_id = if let Some(&fid_existing) = file_ids.get(&func.file_name) {
            fid_existing
        } else {
            let new_fid = dwarf.unit.line_program.add_file(
                LineString::String(func.file_name.as_bytes().to_vec()),
                dir_id,
                None,
            );
            file_ids.insert(func.file_name.clone(), new_fid);
            new_fid
        };
        let sym_id = product.function_symbol(func.fid);
        let sym_index = sym_lookup.len();
        sym_lookup.push(sym_id);
        let _ = idx;

        let sub_id = dwarf.unit.add(root_id, constants::DW_TAG_subprogram);
        {
            let sub = dwarf.unit.get_mut(sub_id);
            sub.set(
                constants::DW_AT_name,
                AttributeValue::String(func.name.as_bytes().to_vec()),
            );
            sub.set(
                constants::DW_AT_low_pc,
                AttributeValue::Address(Address::Symbol {
                    symbol: sym_index,
                    addend: 0,
                }),
            );
            sub.set(
                constants::DW_AT_high_pc,
                AttributeValue::Udata(func.code_len),
            );
            sub.set(
                constants::DW_AT_decl_file,
                AttributeValue::FileIndex(Some(file_id)),
            );
            if let Some((_, first_loc)) = func.srclocs.first() {
                sub.set(
                    constants::DW_AT_decl_line,
                    AttributeValue::Udata(u64::from(first_loc.bits())),
                );
            }
        }

        dwarf
            .unit
            .line_program
            .begin_sequence(Some(Address::Symbol {
                symbol: sym_index,
                addend: 0,
            }));
        let mut last_line: Option<u64> = None;
        for &(offset, srcloc) in &func.srclocs {
            let line = u64::from(srcloc.bits());
            if line == 0 {
                continue;
            }
            if last_line == Some(line) {
                continue;
            }
            last_line = Some(line);
            let row = dwarf.unit.line_program.row();
            row.file = file_id;
            row.line = line;
            row.column = 1;
            row.is_statement = true;
            row.address_offset = u64::from(offset);
            dwarf.unit.line_program.generate_row();
        }
        dwarf.unit.line_program.end_sequence(func.code_len);
    }

    let mut sections = Sections::new(DebugSectionWriter::new(endian));
    dwarf
        .write(&mut sections)
        .map_err(|e| format!("failed to serialize DWARF debug sections: {e}"))?;

    let bin_format = product.object.format();
    let mut section_ids: HashMap<SectionId, object::write::SectionId> = HashMap::new();
    let mut pending_sections: Vec<(SectionId, object::write::SectionId, Vec<PendingReloc>)> =
        Vec::new();

    sections.for_each(|id, writer| -> Result<(), String> {
        if writer.buf.slice().is_empty() {
            return Ok(());
        }
        let (segment, name) = format_debug_section_name(bin_format, id);
        let obj_sec_id = product
            .object
            .add_section(segment, name, SectionKind::Debug);
        let sec = product.object.section_mut(obj_sec_id);
        sec.set_data(writer.buf.slice().to_vec(), 1);
        section_ids.insert(id, obj_sec_id);
        pending_sections.push((id, obj_sec_id, writer.relocs.clone()));
        Ok(())
    })?;

    for (_, obj_sec_id, relocs) in pending_sections {
        for reloc in relocs {
            let (symbol, kind) = match reloc.kind {
                PendingRelocKind::Symbol(idx) => {
                    let sym = sym_lookup.get(idx).copied().ok_or_else(|| {
                        "DWARF relocation refers to unknown function symbol".to_string()
                    })?;
                    (sym, RelocationKind::Absolute)
                }
                PendingRelocKind::Section(target_id) => {
                    let Some(&target_obj_sec) = section_ids.get(&target_id) else {
                        continue;
                    };
                    let sym = product.object.section_symbol(target_obj_sec);
                    let kind = if bin_format == BinaryFormat::Coff {
                        RelocationKind::SectionOffset
                    } else {
                        RelocationKind::Absolute
                    };
                    (sym, kind)
                }
            };
            product
                .object
                .add_relocation(
                    obj_sec_id,
                    Relocation {
                        offset: reloc.offset,
                        symbol,
                        addend: reloc.addend,
                        flags: RelocationFlags::Generic {
                            kind,
                            encoding: RelocationEncoding::Generic,
                            size: reloc.size * 8,
                        },
                    },
                )
                .map_err(|e| format!("failed to add DWARF relocation: {e}"))?;
        }
    }

    Ok(())
}
