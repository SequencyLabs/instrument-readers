pub const NAMES: &[&str] = &[
    "run.raw",
    "run.sld",
    "run.lcd",
    "run.lcm",
    "run.cdf",
    "run.ch",
    "run.ms",
    "run.dx",
    "run.rx",
    "run.acaml",
    "run.spa",
    "run.spe",
    "run.sp2",
    "run.all",
    "run.sca",
    "run.txt",
    "run.mnova",
    "run.icm",
    "run.wkl",
    "run.orgmth",
    "run.filterdata",
    "run.sfd",
    "header.xml",
    "injection.acmd",
    "Base/InjectionACAML",
    "run.raw/_HEADER.TXT",
    "run.raw/_extern.inf",
    "run.raw/_FUNC001.DAT",
    "run.raw/_FUNC001.IDX",
    "run.raw/_FUNC001.STS",
    "run.raw/_CHRO001.DAT",
    "run.raw/_CHRO001.IDX",
    "run.raw/_FUNCTNS.INF",
    "run.d/AcqData/sample_info.xml",
    "run.d/AcqData/Contents.xml",
    "run.d/AcqData/MSTS.xml",
    "run.d/AcqData/AcqMethod.xml",
    "run.d/AcqData/MSScan.bin",
    "run.d/AcqData/MSScan.xsd",
    "run.d/AcqData/MSProfile.bin",
    "run.d/AcqData/MSPeak.bin",
    "run.d/AcqData/DAD1.cd",
    "run.d/AcqData/DAD1.cg",
    "run.d/Results/qualresult.bin",
    "run.d/Results/1_1.stg",
    "10/acqus",
    "10/acqu2s",
    "10/fid",
    "10/ser",
    "10/audita.txt",
    "10/pdata/1/procs",
    "10/pdata/1/proc2s",
    "10/pdata/1/1r",
    "10/pdata/1/1i",
    "10/pdata/1/2rr",
    "10/pdata/1/peaks",
    "10/pdata/1/title",
];

pub struct File {
    name: &'static str,
    data: Vec<u8>,
}

pub fn name(index: u8) -> &'static str {
    NAMES[usize::from(index) % NAMES.len()]
}

pub fn files(mut data: &[u8]) -> Option<Vec<File>> {
    let (&count, rest) = data.split_first()?;
    data = rest;
    let count = usize::from(count % 6) + 1;
    let mut files = Vec::with_capacity(count);
    for _ in 1..count {
        let (&index, rest) = data.split_first()?;
        let len = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let body = rest.get(4..4 + len)?;
        files.push(File {
            name: name(index),
            data: body.to_vec(),
        });
        data = &rest[4 + len..];
    }
    let (&index, rest) = data.split_first()?;
    files.push(File {
        name: name(index),
        data: rest.to_vec(),
    });
    Some(files)
}

pub fn borrowed(files: &[File]) -> Vec<(&str, &[u8])> {
    files.iter().map(|f| (f.name, f.data.as_slice())).collect()
}
