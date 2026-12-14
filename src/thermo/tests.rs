mod cleaning;
mod reading;

use crate::ole::OLE_MAGIC;
use crate::tests::common::{END_OF_CHAIN, FAT_SECT};
use crate::thermo::types::{
    FILE_HEADER_LEN, FILE_TYPE_METHOD, FILE_TYPE_RAW, INJECTION_LEN, MAGIC,
    RAW_FILE_INFO_FIXED_LEN, RUN_HEADER_LEN, SEQ_ROW_MID_WORD_BEFORE_STRING, SEQ_ROW_STRING_COUNT,
    VERSION,
};

const SCAN_EVENT_PREAMBLE_LEN: usize = 136;
const PREAMBLE_POLARITY: usize = 4;

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn pstr(s: &str) -> Vec<u8> {
    let text = utf16(s);
    [&(text.len() as u32 / 2).to_le_bytes()[..], &text].concat()
}

fn fixed(s: &str, width: usize) -> Vec<u8> {
    let mut out = utf16(s);
    out.resize(width, 0);
    out
}

fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
    buf[at..at + bytes.len()].copy_from_slice(bytes);
}

fn gdh(fields: &[(u32, u32, &str)]) -> Vec<u8> {
    let mut out = (fields.len() as u32).to_le_bytes().to_vec();
    for &(dtype, len, label) in fields {
        out.extend(dtype.to_le_bytes());
        out.extend(len.to_le_bytes());
        out.extend(pstr(label));
    }
    out
}

fn file_header(file_type: u16, logins: [&str; 4]) -> Vec<u8> {
    let mut h = vec![0u8; FILE_HEADER_LEN];
    put(&mut h, 0, MAGIC);
    put(&mut h, 0x22, &file_type.to_le_bytes());
    put(&mut h, 0x24, &VERSION.to_le_bytes());
    for at in [0x28, 0x98] {
        put(&mut h, at, &133_400_000_000_000_000u64.to_le_bytes());
    }
    for (at, login) in [0x30, 0x62, 0xA0, 0xD2].into_iter().zip(logins) {
        put(&mut h, at, &fixed(login, 50));
    }
    h
}

fn seq_row(texts: &[(usize, &str)]) -> Vec<u8> {
    let mut row = vec![0u8; INJECTION_LEN];
    put(&mut row, 24, &1.0f64.to_le_bytes());
    put(&mut row, 56, &1.0f64.to_le_bytes());
    for i in 0..SEQ_ROW_STRING_COUNT {
        if i == SEQ_ROW_MID_WORD_BEFORE_STRING {
            row.extend(0u32.to_le_bytes());
        }
        let text = texts.iter().find(|&&(at, _)| at == i).map_or("", |t| t.1);
        row.extend(pstr(text));
    }
    row
}

fn run_header(kind: u32, at: usize, scans: u32, status_records: u32) -> Vec<u8> {
    let mut rh = vec![0u8; RUN_HEADER_LEN];
    put(&mut rh, 0, &1u32.to_le_bytes());
    put(&mut rh, 16, &status_records.to_le_bytes());
    if kind == 0 {
        put(&mut rh, 8, &1u32.to_le_bytes());
        put(&mut rh, 12, &scans.to_le_bytes());
        put(&mut rh, 0x30, &900.0f64.to_le_bytes());
        put(&mut rh, 0x38, &40.0f64.to_le_bytes());
        put(&mut rh, 0x40, &500.0f64.to_le_bytes());
        put(&mut rh, 0x48, &0.5f64.to_le_bytes());
        put(&mut rh, 0x50, &2.5f64.to_le_bytes());
        put(&mut rh, 0x248, &1u32.to_le_bytes());
        put(&mut rh, 0x1CD4, &scans.to_le_bytes());
        put(&mut rh, 0x1CD8, &1u32.to_le_bytes());
    }
    put(&mut rh, 0xE80, &0.5f64.to_le_bytes());
    put(&mut rh, 0x1CE8, &2u32.to_le_bytes());
    put(&mut rh, 0x1CEC, &2u32.to_le_bytes());
    put(&mut rh, 0x1D28, &kind.to_le_bytes());
    put(&mut rh, 0x1D30, &(at as u64).to_le_bytes());
    rh
}

fn ole(streams: &[(&str, &[u8])], mini: bool) -> Vec<u8> {
    const SECTOR: usize = 512;
    const SLACK: &[u8] = b"LEFTOVER_SLACK_BYTES";
    fn run(bytes: &[u8], unit: usize, data: &mut Vec<u8>, table: &mut Vec<u32>) -> u32 {
        let first = table.len() as u32;
        let n = bytes.len().div_ceil(unit);
        data.extend_from_slice(bytes);
        data.resize(data.len().next_multiple_of(unit), 0);
        table.extend((1..=n).map(|i| {
            if i == n {
                END_OF_CHAIN
            } else {
                first + i as u32
            }
        }));
        first
    }

    let (mut sectors, mut fat, mut ministream, mut minifat) = (vec![], vec![], vec![], vec![]);
    let mut starts = Vec::new();
    for &(_, content) in streams {
        starts.push(if content.is_empty() {
            END_OF_CHAIN
        } else if mini {
            run(content, 64, &mut ministream, &mut minifat)
        } else {
            let pad = content.len().next_multiple_of(SECTOR) - content.len();
            let slack = [content, &SLACK[..pad.min(SLACK.len())]].concat();
            run(&slack, SECTOR, &mut sectors, &mut fat)
        });
    }
    let (root, minifat_first, minifat_sectors) = if mini {
        let root = run(&ministream, SECTOR, &mut sectors, &mut fat);
        let mut table: Vec<u8> = minifat.iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
        table.resize(table.len().next_multiple_of(SECTOR), 0xFF);
        let first = run(&table, SECTOR, &mut sectors, &mut fat);
        (root, first, table.len() / SECTOR)
    } else {
        (END_OF_CHAIN, END_OF_CHAIN, 0)
    };

    let mut storages: Vec<&str> = Vec::new();
    for &(path, _) in streams {
        if let Some((parent, _)) = path.split_once('/')
            && !storages.contains(&parent)
        {
            storages.push(parent);
        }
    }
    let mut entries = vec![("Root Entry", 5, root, ministream.len())];
    entries.extend(storages.iter().map(|&s| (s, 1, 0, 0)));
    let mut children: Vec<Vec<u32>> = vec![(1..=storages.len() as u32).collect()];
    children.extend(storages.iter().map(|_| Vec::new()));
    for (&(path, content), &start) in streams.iter().zip(&starts) {
        let (parent, name) = path.split_once('/').map_or((0, path), |(parent, name)| {
            (
                1 + storages.iter().position(|&s| s == parent).unwrap(),
                name,
            )
        });
        children[parent].push(entries.len() as u32);
        entries.push((name, 2, start, content.len()));
    }
    let mut dir = vec![0u8; entries.len().div_ceil(4) * SECTOR];
    for (i, slot) in dir.chunks_mut(128).enumerate() {
        slot[68..80].fill(0xFF);
        let Some(&(name, kind, start, size)) = entries.get(i) else {
            continue;
        };
        let name = utf16(name);
        put(slot, 0, &name);
        put(slot, 64, &(name.len() as u16 + 2).to_le_bytes());
        slot[66] = kind;
        slot[67] = 1;
        put(slot, 116, &start.to_le_bytes());
        put(slot, 120, &(size as u32).to_le_bytes());
    }
    for (parent, kids) in children.iter().enumerate() {
        let links =
            std::iter::once(parent * 128 + 76).chain(kids.iter().map(|&k| k as usize * 128 + 72));
        for (at, kid) in links.zip(kids) {
            put(&mut dir, at, &kid.to_le_bytes());
        }
    }
    let dir_first = run(&dir, SECTOR, &mut sectors, &mut fat);
    let fat_sector = fat.len() as u32;
    fat.push(FAT_SECT);
    let mut table: Vec<u8> = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    table.resize(SECTOR, 0xFF);
    sectors.extend(table);

    let mut out = vec![0u8; SECTOR];
    put(&mut out, 0, &OLE_MAGIC);
    for (at, v) in [(24, 0x3Eu16), (26, 3), (28, 0xFFFE), (30, 9), (32, 6)] {
        put(&mut out, at, &v.to_le_bytes());
    }
    let cutoff = if mini { 4096 } else { 0 };
    for (at, v) in [
        (44, 1),
        (48, dir_first),
        (56, cutoff),
        (60, minifat_first),
        (64, minifat_sectors as u32),
        (68, END_OF_CHAIN),
        (76, fat_sector),
    ] {
        put(&mut out, at, &v.to_le_bytes());
    }
    out[80..].fill(0xFF);
    out.extend(sectors);
    out
}

const SII_XML: &str = concat!(
    "<CmData><Server value=\"WORKSTATION01\"/>",
    "<Name value=\"CustomMethod\"/>",
    "<Property Name=\"UserName\" Value=\"AliceChemist\"/>",
    "<Property Name=\"ComputerName\" Value=\"WORKSTATION01\"/>",
    "<Property Name=\"Comment\" Value=\"测试备注\"/>",
    "<Property Name=\"Nominal\" Value=\"150.0\"/>",
    "</CmData>"
);

struct Method<'a> {
    sii: &'a str,
    mini: bool,
}

impl Default for Method<'_> {
    fn default() -> Self {
        Self {
            sii: SII_XML,
            mini: false,
        }
    }
}

impl Method<'_> {
    fn build(&self) -> Vec<u8> {
        let logins = ["LAB\\lcq_user", "STALE_LOGIN_TAIL", "LAB\\lcq_editor", ""];
        let mut lcq = file_header(FILE_TYPE_METHOD, logins);
        lcq[0x62..0x64].fill(0);
        let sii_text =
            utf16("Name: 定制方法\r\nInstrument: GC on WORKSTATION01\r\nComment: 备注\r\n");
        let tsq_text = utf16("Description: 质谱方法说明\r\nScanRate: 500\r\n");
        let streams: Vec<(&str, &[u8])> = vec![
            ("AuditData", &[0; 4]),
            ("LCQ Header", &lcq),
            ("SiiXcalibur/Data", self.sii.as_bytes()),
            ("SiiXcalibur/Text", &sii_text),
            ("TSQ8/Data", b"\x1f\x8b\x08 method settings"),
            ("TSQ8/Text", &tsq_text),
        ];
        let ole = ole(&streams, self.mini);
        let logins = ["LAB\\method_author", "", "LAB\\method_editor", ""];
        let mut out = file_header(FILE_TYPE_METHOD, logins);
        out.extend((ole.len() as u32).to_le_bytes());
        out.extend(pstr("C:\\TraceFinderData\\Methods\\Secret.meth"));
        out.extend(2u32.to_le_bytes());
        for device in [
            "Thermo Scientific SII for Xcalibur",
            "SiiXcalibur",
            "Thermo TSQ Series",
            "TSQ8",
        ] {
            out.extend(pstr(device));
        }
        out.extend(ole);
        out
    }
}

struct Event {
    segment: u32,
    constants: [u8; 4],
    reactions: Vec<(f64, f64, f64)>,
}

struct Scan {
    event: u32,
    rt: f64,
    peaks: Vec<(f32, f32)>,
}

struct Log {
    fields: Vec<(u32, u32, &'static str)>,
    records: u32,
    bytes: Vec<u8>,
}

fn events() -> Vec<Event> {
    let event = |constants, reactions| Event {
        segment: 0,
        constants,
        reactions,
    };
    vec![
        event([1, 0, 1, 0], Vec::new()),
        event([1, 0, 2, 3], vec![(300.25, 1.0, 25.0)]),
        event([1, 0, 0xFF, 0], vec![(91.0, 0.7, 15.0)]),
    ]
}

fn scans() -> Vec<Scan> {
    let scan = |event, rt, peaks| Scan { event, rt, peaks };
    vec![
        scan(0, 0.5, vec![(50.0, 100.0), (91.0, 500.0), (120.5, 7.0)]),
        scan(1, 1.0, vec![(150.0, 42.0)]),
        scan(2, 1.5, Vec::new()),
        scan(0, 2.0, vec![(60.0, 1.0), (61.0, 2.0)]),
    ]
}

fn pump_log(mode: &str) -> Log {
    let mut bytes = Vec::new();
    for (t, pressure, oven) in [
        (0.1f32, 120.5f32, 40.0f64),
        (1.0, 121.0, 80.0),
        (2.0, 0.0, 120.0),
    ] {
        bytes.extend(t.to_le_bytes());
        bytes.extend(pressure.to_le_bytes());
        bytes.extend(fixed(mode, 8));
        bytes.extend(oven.to_le_bytes());
    }
    Log {
        fields: vec![
            (0, 0, "Pump"),
            (10, 0, "Pump Pressure"),
            (13, 4, "Pump Mode"),
            (11, 0, "Oven Temperature"),
        ],
        records: 3,
        bytes,
    }
}

struct Raw<'a> {
    logins: [&'a str; 4],
    row: Vec<(usize, &'a str)>,
    method: Option<Method<'a>>,
    events: Vec<Event>,
    scans: Vec<Scan>,
    packet_type: u32,
    serial: &'a str,
    aux: Option<Log>,
    status: Log,
    tune: Vec<u8>,
}

impl Default for Raw<'_> {
    fn default() -> Self {
        Self {
            logins: [""; 4],
            row: vec![(1, "Sample 7")],
            method: None,
            events: events(),
            scans: scans(),
            packet_type: 24,
            serial: "",
            aux: Some(pump_log("On")),
            status: Log {
                fields: vec![
                    (10, 0, "Ion Source Temp Actual:"),
                    (12, 8, "CI Reagent Gas Port:"),
                ],
                records: 1,
                bytes: [&[0; 4], &250.0f32.to_le_bytes()[..], b"Off\0\0\0\0\0"].concat(),
            },
            tune: [
                gdh(&[(10, 0, "Electron Energy:")]),
                70.0f32.to_le_bytes().to_vec(),
            ]
            .concat(),
        }
    }
}

fn raw<'a>(edit: impl FnOnce(&mut Raw<'a>)) -> Vec<u8> {
    let mut raw = Raw::default();
    edit(&mut raw);
    raw.build()
}

impl Raw<'_> {
    fn build(&self) -> Vec<u8> {
        let mut buf = file_header(FILE_TYPE_RAW, self.logins);
        buf.extend(seq_row(&self.row));
        buf.extend([0u8; 24]);
        buf.extend(pstr(""));
        let rfi = buf.len();
        buf.resize(rfi + RAW_FILE_INFO_FIXED_LEN, 0);
        put(
            &mut buf,
            rfi,
            &u32::from(self.method.is_some()).to_le_bytes(),
        );
        for _ in 0..6 {
            buf.extend(pstr(""));
        }
        if let Some(method) = &self.method {
            buf.extend(method.build());
        }
        let data_addr = buf.len();
        put(&mut buf, rfi + 0x328, &(data_addr as u64).to_le_bytes());

        let mut index = Vec::new();
        for (i, scan) in self.scans.iter().enumerate() {
            let start = (buf.len() - data_addr) as u32;
            for &(mz, intensity) in &scan.peaks {
                buf.extend(mz.to_le_bytes());
                buf.extend(intensity.to_le_bytes());
            }
            buf.extend(std::iter::repeat_n(0u8, scan.peaks.len()));
            let packet = (buf.len() - data_addr) as u64;
            let mut header = [0u8; 56];
            put(&mut header, 4, &40.0f32.to_le_bytes());
            put(&mut header, 8, &500.0f32.to_le_bytes());
            put(&mut header, 12, &0.25f64.to_le_bytes());
            put(&mut header, 20, &start.to_le_bytes());
            put(
                &mut header,
                48,
                &(scan.peaks.len() as u32 * 8).to_le_bytes(),
            );
            buf.extend(header);

            let tic: f64 = scan.peaks.iter().map(|&(_, i)| f64::from(i)).sum();
            let mut entry = [0u8; 88];
            put(&mut entry, 8, &scan.event.to_le_bytes());
            put(&mut entry, 12, &(i as u32 + 1).to_le_bytes());
            put(&mut entry, 16, &self.packet_type.to_le_bytes());
            put(&mut entry, 20, &2u32.to_le_bytes());
            for (at, v) in [
                (24, scan.rt),
                (32, tic),
                (40, 100.0),
                (48, 91.0),
                (56, 40.0),
                (64, 500.0),
            ] {
                put(&mut entry, at, &v.to_le_bytes());
            }
            put(&mut entry, 72, &packet.to_le_bytes());
            index.extend(entry);
        }

        let mut controllers = Vec::new();
        if let Some(aux) = &self.aux {
            let aux_data = buf.len();
            buf.extend(0u32.to_le_bytes());
            let at = buf.len();
            buf.extend(run_header(5, at, 0, aux.records));
            for w in [1u32, 5, 1] {
                buf.extend(w.to_le_bytes());
            }
            for _ in 0..8 {
                buf.extend(pstr(""));
            }
            buf.extend(gdh(&[]));
            buf.extend(gdh(&aux.fields));
            let log = buf.len();
            buf.extend(&aux.bytes);
            let errors = buf.len();
            buf.extend(0u32.to_le_bytes());
            let end = buf.len();
            for (off, v) in [
                (0x1CF0, end),
                (0x1CF8, aux_data),
                (0x1D00, log),
                (0x1D08, errors),
            ] {
                put(&mut buf, at + off, &(v as u64).to_le_bytes());
            }
            controllers.push((5u32, at));
        }

        let ms = buf.len();
        let scans = self.scans.len() as u32;
        buf.extend(run_header(0, ms, scans, self.status.records));
        for w in [1u32, 0, 0] {
            buf.extend(w.to_le_bytes());
        }
        for s in ["", "TSQ 9610", self.serial, "", "", "", "", ""] {
            buf.extend(pstr(s));
        }
        buf.extend(gdh(&self.status.fields));
        let ms_log = buf.len();
        buf.extend(&self.status.bytes);
        let ms_errors = buf.len();
        buf.extend(0u32.to_le_bytes());

        let events = &self.events;
        let segments = events.iter().map(|e| e.segment + 1).max().unwrap_or(1);
        buf.extend(segments.to_le_bytes());
        for (i, event) in events.iter().enumerate() {
            if i == 0 || events[i - 1].segment != event.segment {
                let in_segment = events.iter().filter(|e| e.segment == event.segment).count();
                buf.extend((in_segment as u32).to_le_bytes());
            }
            let mut preamble = [0u8; SCAN_EVENT_PREAMBLE_LEN];
            put(&mut preamble, PREAMBLE_POLARITY, &event.constants);
            buf.extend(preamble);
            buf.extend((event.reactions.len() as u32).to_le_bytes());
            for &(mass, width, energy) in &event.reactions {
                for v in [mass, width, energy] {
                    buf.extend(v.to_le_bytes());
                }
                buf.extend(1u32.to_le_bytes());
                buf.extend([0u8; 28]);
            }
            buf.extend(1u32.to_le_bytes());
            buf.extend(40.0f64.to_le_bytes());
            buf.extend(500.0f64.to_le_bytes());
            buf.extend([0u8; 12]);
            buf.extend(pstr("Scan"));
        }
        buf.extend(gdh(&[(3, 0, "Scan Has Saturated Peaks:")]));
        buf.extend(&self.tune);
        let ms_index = buf.len();
        buf.extend(index);
        let ms_trailer = buf.len();
        buf.extend(0u32.to_le_bytes());
        buf.extend((0..scans).map(|i| u8::from(i == 0)));
        for (off, v) in [
            (0x1CF0, ms_index),
            (0x1CF8, data_addr),
            (0x1D00, ms_log),
            (0x1D08, ms_errors),
            (0x1D18, ms_trailer),
            (0x1D20, ms_trailer),
        ] {
            put(&mut buf, ms + off, &(v as u64).to_le_bytes());
        }
        controllers.push((0, ms));

        for (i, &(kind, at)) in controllers.iter().enumerate() {
            let slot = rfi + 0x330 + 16 * i;
            put(&mut buf, slot, &kind.to_le_bytes());
            put(&mut buf, slot + 8, &(at as u64).to_le_bytes());
        }
        let count = (controllers.len() as u32).to_le_bytes();
        put(&mut buf, rfi + 0x1C, &count);
        put(&mut buf, rfi + 0x20, &count);
        buf
    }
}
