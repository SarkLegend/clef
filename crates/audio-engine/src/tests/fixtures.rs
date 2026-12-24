use std::io::Write;

use tempfile::NamedTempFile;
pub(super) fn wav(rate: u32, channels: u16, samples: &[i16]) -> NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    let size = u32::try_from(samples.len() * 2).unwrap();
    let stride = channels * 2;
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + size).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt \x10\0\0\0\x01\0").unwrap();
    file.write_all(&channels.to_le_bytes()).unwrap();
    file.write_all(&rate.to_le_bytes()).unwrap();
    file.write_all(&(rate * u32::from(stride)).to_le_bytes())
        .unwrap();
    file.write_all(&stride.to_le_bytes()).unwrap();
    file.write_all(b"\x10\0data").unwrap();
    file.write_all(&size.to_le_bytes()).unwrap();
    for sample in samples {
        file.write_all(&sample.to_le_bytes()).unwrap();
    }
    file
}

pub(super) fn mp3(suffix: &str) -> NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(suffix).tempfile().unwrap();
    // MPEG-1 Layer III, 128 kbps, 44.1 kHz. Zero side information encodes silence.
    let mut frame = [0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    for _ in 0..4 {
        file.write_all(&frame).unwrap();
    }
    file
}

pub(super) fn flac() -> NamedTempFile {
    use symphonia::core::{
        checksum::{Crc8Ccitt, Crc16Ansi},
        io::Monitor,
    };

    let mut file = tempfile::Builder::new().suffix(".flac").tempfile().unwrap();
    // STREAMINFO describes 16 mono samples at 8 kHz, with no MD5 signature.
    file.write_all(b"fLaC\x80\0\0\x22\0\x10\0\x10").unwrap();
    file.write_all(&[0; 6]).unwrap();
    file.write_all(&((8000u64 << 44) | (15 << 36) | 16).to_be_bytes())
        .unwrap();
    file.write_all(&[0; 16]).unwrap();

    let mut frame = vec![0xff, 0xf8, 0x64, 0x08, 0, 15];
    let mut header_crc = Crc8Ccitt::new(0);
    header_crc.process_buf_bytes(&frame);
    frame.extend([header_crc.crc(), 0x02]);
    for _ in 0..16 {
        frame.extend(8192i16.to_be_bytes());
    }
    let mut crc = Crc16Ansi::new(0);
    crc.process_buf_bytes(&frame);
    frame.extend(crc.crc().to_be_bytes());
    file.write_all(&frame).unwrap();
    file
}

struct BitWriterRtl {
    bytes: Vec<u8>,
    bit_pos: u8,
}

impl BitWriterRtl {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_pos: 0,
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        for i in 0..count {
            if self.bit_pos == 0 {
                self.bytes.push(0);
            }
            if (value >> i) & 1 != 0
                && let Some(last) = self.bytes.last_mut()
            {
                *last |= 1 << self.bit_pos;
            }
            self.bit_pos = (self.bit_pos + 1) % 8;
        }
    }
}

struct BitWriterLtr {
    bytes: Vec<u8>,
    bit_pos: u8,
}

impl BitWriterLtr {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_pos: 0,
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        for i in (0..count).rev() {
            if self.bit_pos == 0 {
                self.bytes.push(0);
            }
            if (value >> i) & 1 != 0
                && let Some(last) = self.bytes.last_mut()
            {
                *last |= 1 << (7 - self.bit_pos);
            }
            self.bit_pos = (self.bit_pos + 1) % 8;
        }
    }
}

fn ogg_page(serial: u32, seq: u32, header_type: u8, absgp: i64, packets: &[&[u8]]) -> Vec<u8> {
    use symphonia::core::{checksum::Crc32, io::Monitor};

    let mut page = Vec::new();
    page.extend_from_slice(b"OggS");
    page.push(0);
    page.push(header_type);
    page.extend_from_slice(&absgp.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    page.extend_from_slice(&[0; 4]); // CRC placeholder
    let mut lacing = Vec::new();
    for packet in packets {
        let mut remaining = packet.len();
        while remaining >= 255 {
            lacing.push(255);
            remaining -= 255;
        }
        lacing.push(u8::try_from(remaining).unwrap());
    }
    page.push(u8::try_from(lacing.len()).unwrap());
    page.extend_from_slice(&lacing);
    for packet in packets {
        page.extend_from_slice(packet);
    }
    let mut crc = Crc32::new(0);
    crc.process_buf_bytes(&page);
    let checksum = crc.crc();
    page[22..26].copy_from_slice(&checksum.to_le_bytes());
    page
}

pub(super) fn ogg_vorbis(rate: u32, audio_packets: usize) -> NamedTempFile {
    let mut ident = Vec::new();
    ident.push(1);
    ident.extend_from_slice(b"vorbis");
    ident.extend_from_slice(&0_u32.to_le_bytes()); // version
    ident.push(1); // mono
    ident.extend_from_slice(&rate.to_le_bytes());
    ident.extend_from_slice(&[0; 12]); // max/nominal/min bitrates
    ident.push(0x66); // bs0 = 64, bs1 = 64
    ident.push(1); // framing

    let mut comment = Vec::new();
    comment.push(3);
    comment.extend_from_slice(b"vorbis");
    comment.extend_from_slice(&0_u32.to_le_bytes()); // vendor len
    comment.extend_from_slice(&0_u32.to_le_bytes()); // comment count
    comment.push(1); // framing

    let mut bw = BitWriterRtl::new();
    // 1 codebook (dim=1, entries=2, code lengths [1, 1], lookup=0)
    bw.write_bits(0, 8);
    bw.write_bits(0x56_43_42, 24);
    bw.write_bits(1, 16);
    bw.write_bits(2, 24);
    bw.write_bits(0, 1); // not length-ordered
    bw.write_bits(0, 1); // dense
    bw.write_bits(0, 5); // len 1
    bw.write_bits(0, 5); // len 1
    bw.write_bits(0, 4); // lookup_type 0
    // 1 time domain transform placeholder
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    // 1 floor0 (order=1, rate=8000, bark_map=64, amp_bits=1, amp_offset=0, 1 book=[0])
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(1, 8);
    bw.write_bits(rate, 16);
    bw.write_bits(64, 16);
    bw.write_bits(1, 6);
    bw.write_bits(0, 8);
    bw.write_bits(0, 4);
    bw.write_bits(0, 8);
    // 1 residue0 (begin=0, end=32, partition_size=1, classifications=1, classbook=0, unused)
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(0, 24);
    bw.write_bits(32, 24);
    bw.write_bits(0, 24);
    bw.write_bits(0, 6);
    bw.write_bits(0, 8);
    bw.write_bits(0, 3);
    bw.write_bits(0, 1);
    // 1 mapping0 (1 submap, no coupling, unused=0, floor=0, residue=0)
    bw.write_bits(0, 6);
    bw.write_bits(0, 16);
    bw.write_bits(0, 1);
    bw.write_bits(0, 1);
    bw.write_bits(0, 2);
    bw.write_bits(0, 8);
    bw.write_bits(0, 8);
    bw.write_bits(0, 8);
    // 1 mode (short window, mapping=0)
    bw.write_bits(0, 6);
    bw.write_bits(0, 1);
    bw.write_bits(0, 16);
    bw.write_bits(0, 16);
    bw.write_bits(0, 8);
    bw.write_bits(1, 1); // framing

    let mut setup = Vec::new();
    setup.push(5);
    setup.extend_from_slice(b"vorbis");
    setup.extend_from_slice(&bw.bytes);

    let mut file = tempfile::Builder::new().suffix(".ogg").tempfile().unwrap();
    file.write_all(&ogg_page(1, 0, 0x02, 0, &[&ident])).unwrap();
    file.write_all(&ogg_page(1, 1, 0x00, 0, &[&comment, &setup]))
        .unwrap();
    let silent = [0_u8; 1];
    let pkts: Vec<&[u8]> = vec![&silent; audio_packets];
    let frames = i64::try_from(audio_packets.saturating_sub(1) * 32).unwrap();
    file.write_all(&ogg_page(1, 2, 0x04, frames, &pkts))
        .unwrap();
    file
}

fn mp4_atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut atom = Vec::with_capacity(8 + payload.len());
    atom.extend_from_slice(&(u32::try_from(8 + payload.len()).unwrap()).to_be_bytes());
    atom.extend_from_slice(kind);
    atom.extend_from_slice(payload);
    atom
}

fn build_m4a(
    rate: u32,
    channels: u16,
    sample_entry: Vec<u8>,
    sample_duration: u32,
    samples: &[Vec<u8>],
) -> NamedTempFile {
    let total_duration = u32::try_from(samples.len()).unwrap() * sample_duration;

    let mut ftyp = Vec::new();
    ftyp.extend_from_slice(b"M4A ");
    ftyp.extend_from_slice(&0_u32.to_be_bytes());
    ftyp.extend_from_slice(b"M4A isom");
    let ftyp = mp4_atom(b"ftyp", &ftyp);

    let mut mvhd = Vec::new();
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // version + flags
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // created
    mvhd.extend_from_slice(&0_u32.to_be_bytes()); // modified
    mvhd.extend_from_slice(&rate.to_be_bytes());
    mvhd.extend_from_slice(&total_duration.to_be_bytes());
    mvhd.extend_from_slice(&0x0001_0000_u32.to_be_bytes()); // rate 1.0
    mvhd.extend_from_slice(&0x0100_u16.to_be_bytes()); // volume 1.0
    mvhd.extend_from_slice(&[0; 10]); // reserved
    mvhd.extend_from_slice(&[
        0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x40, 0, 0, 0,
    ]); // unity matrix
    mvhd.extend_from_slice(&[0; 24]); // pre-defined
    mvhd.extend_from_slice(&2_u32.to_be_bytes()); // next track id

    let mut tkhd = Vec::new();
    tkhd.extend_from_slice(&0x0000_0003_u32.to_be_bytes()); // version 0, enabled+in_movie
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&1_u32.to_be_bytes()); // track id
    tkhd.extend_from_slice(&0_u32.to_be_bytes());
    tkhd.extend_from_slice(&total_duration.to_be_bytes());
    tkhd.extend_from_slice(&[0; 8]);
    tkhd.extend_from_slice(&0_u16.to_be_bytes()); // layer
    tkhd.extend_from_slice(&0_u16.to_be_bytes()); // alt group
    tkhd.extend_from_slice(&0x0100_u16.to_be_bytes()); // volume
    tkhd.extend_from_slice(&0_u16.to_be_bytes());
    tkhd.extend_from_slice(&[
        0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x40, 0, 0, 0,
    ]);
    tkhd.extend_from_slice(&[0; 8]); // width + height

    let mut mdhd = Vec::new();
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&0_u32.to_be_bytes());
    mdhd.extend_from_slice(&rate.to_be_bytes());
    mdhd.extend_from_slice(&total_duration.to_be_bytes());
    mdhd.extend_from_slice(&0x55c4_0000_u32.to_be_bytes()); // und language

    let mut hdlr = Vec::new();
    hdlr.extend_from_slice(&0_u32.to_be_bytes());
    hdlr.extend_from_slice(&0_u32.to_be_bytes());
    hdlr.extend_from_slice(b"soun");
    hdlr.extend_from_slice(&[0; 12]);
    hdlr.push(0);

    let mut stsd = Vec::new();
    stsd.extend_from_slice(&0_u32.to_be_bytes());
    stsd.extend_from_slice(&1_u32.to_be_bytes());
    stsd.extend_from_slice(&sample_entry);

    let mut stts = Vec::new();
    stts.extend_from_slice(&0_u32.to_be_bytes());
    stts.extend_from_slice(&1_u32.to_be_bytes());
    stts.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    stts.extend_from_slice(&sample_duration.to_be_bytes());

    let mut stsc = Vec::new();
    stsc.extend_from_slice(&0_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes()); // first chunk
    stsc.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    stsc.extend_from_slice(&1_u32.to_be_bytes()); // sample desc idx

    let mut stsz = Vec::new();
    stsz.extend_from_slice(&0_u32.to_be_bytes());
    stsz.extend_from_slice(&0_u32.to_be_bytes()); // variable sizes
    stsz.extend_from_slice(&(u32::try_from(samples.len()).unwrap()).to_be_bytes());
    let mut mdat_payload = Vec::new();
    for sample in samples {
        stsz.extend_from_slice(&(u32::try_from(sample.len()).unwrap()).to_be_bytes());
        mdat_payload.extend_from_slice(sample);
    }

    let make_moov = |chunk_offset: u32| {
        let mut stco = Vec::new();
        stco.extend_from_slice(&0_u32.to_be_bytes());
        stco.extend_from_slice(&1_u32.to_be_bytes());
        stco.extend_from_slice(&chunk_offset.to_be_bytes());

        let mut stbl = Vec::new();
        stbl.extend_from_slice(&mp4_atom(b"stsd", &stsd));
        stbl.extend_from_slice(&mp4_atom(b"stts", &stts));
        stbl.extend_from_slice(&mp4_atom(b"stsc", &stsc));
        stbl.extend_from_slice(&mp4_atom(b"stsz", &stsz));
        stbl.extend_from_slice(&mp4_atom(b"stco", &stco));

        let mut smhd = Vec::new();
        smhd.extend_from_slice(&[0; 8]);
        let mut url = Vec::new();
        url.extend_from_slice(&1_u32.to_be_bytes());
        let mut dref = Vec::new();
        dref.extend_from_slice(&0_u32.to_be_bytes());
        dref.extend_from_slice(&1_u32.to_be_bytes());
        dref.extend_from_slice(&mp4_atom(b"url ", &url));
        let dinf = mp4_atom(b"dinf", &mp4_atom(b"dref", &dref));

        let mut minf = Vec::new();
        minf.extend_from_slice(&mp4_atom(b"smhd", &smhd));
        minf.extend_from_slice(&dinf);
        minf.extend_from_slice(&mp4_atom(b"stbl", &stbl));

        let mut mdia = Vec::new();
        mdia.extend_from_slice(&mp4_atom(b"mdhd", &mdhd));
        mdia.extend_from_slice(&mp4_atom(b"hdlr", &hdlr));
        mdia.extend_from_slice(&mp4_atom(b"minf", &minf));

        let mut trak = Vec::new();
        trak.extend_from_slice(&mp4_atom(b"tkhd", &tkhd));
        trak.extend_from_slice(&mp4_atom(b"mdia", &mdia));

        let mut moov = Vec::new();
        moov.extend_from_slice(&mp4_atom(b"mvhd", &mvhd));
        moov.extend_from_slice(&mp4_atom(b"trak", &trak));
        mp4_atom(b"moov", &moov)
    };

    let _ = channels;
    let placeholder_moov = make_moov(0);
    let mdat_data_offset = u32::try_from(ftyp.len() + placeholder_moov.len() + 8).unwrap();
    let moov = make_moov(mdat_data_offset);
    let mdat = mp4_atom(b"mdat", &mdat_payload);

    let mut file = tempfile::Builder::new().suffix(".m4a").tempfile().unwrap();
    file.write_all(&ftyp).unwrap();
    file.write_all(&moov).unwrap();
    file.write_all(&mdat).unwrap();
    file
}

pub(super) fn m4a_alac(rate: u32, frames: &[&[i16]]) -> NamedTempFile {
    let frame_len = u32::try_from(frames[0].len()).unwrap();
    let mut cookie = Vec::new();
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // version + flags
    cookie.extend_from_slice(&frame_len.to_be_bytes());
    cookie.push(0); // compatible_version
    cookie.push(16); // bit_depth
    cookie.extend_from_slice(&[40, 10, 14]); // pb, mb, kb
    cookie.push(1); // mono
    cookie.extend_from_slice(&255_u16.to_be_bytes()); // max_run
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // max_frame_bytes
    cookie.extend_from_slice(&0_u32.to_be_bytes()); // avg_bit_rate
    cookie.extend_from_slice(&rate.to_be_bytes());

    let mut entry = Vec::new();
    entry.extend_from_slice(&[0; 6]); // reserved
    entry.extend_from_slice(&1_u16.to_be_bytes()); // data_reference_index
    entry.extend_from_slice(&0_u16.to_be_bytes()); // version 0
    entry.extend_from_slice(&[0; 6]); // revision + vendor
    entry.extend_from_slice(&1_u16.to_be_bytes()); // channels
    entry.extend_from_slice(&16_u16.to_be_bytes()); // sample size
    entry.extend_from_slice(&0_u32.to_be_bytes()); // compression id + packet size
    entry.extend_from_slice(&(rate << 16).to_be_bytes()); // fixed-point 16.16
    entry.extend_from_slice(&mp4_atom(b"alac", &cookie));
    let sample_entry = mp4_atom(b"alac", &entry);

    let packets: Vec<Vec<u8>> = frames
        .iter()
        .map(|pcm| {
            let mut bw = BitWriterLtr::new();
            bw.write_bits(0, 3); // SCE
            bw.write_bits(0, 4); // element instance tag
            bw.write_bits(0, 12); // unused
            bw.write_bits(0, 1); // full frame
            bw.write_bits(0, 2); // shift = 0
            bw.write_bits(1, 1); // uncompressed
            for &sample in *pcm {
                bw.write_bits(u32::from(sample.cast_unsigned()), 16);
            }
            bw.write_bits(7, 3); // END
            bw.bytes
        })
        .collect();
    build_m4a(rate, 1, sample_entry, frame_len, &packets)
}

pub(super) fn m4a_aac(rate: u32, frames: usize) -> NamedTempFile {
    let freq_idx: u8 = match rate {
        48_000 => 3,
        44_100 => 4,
        8_000 => 11,
        _ => panic!("unsupported test rate"),
    };
    // AudioSpecificConfig: AAC-LC (2) | freq_idx (4b) | mono (1) | frame_len=1024 (0) | ...
    let asc = [
        (2_u8 << 3) | (freq_idx >> 1),
        ((freq_idx & 1) << 7) | (1 << 3),
    ];
    let dec_spec = [0x05, 0x02, asc[0], asc[1]];
    let mut dec_cfg = vec![0x04, 13 + u8::try_from(dec_spec.len()).unwrap()];
    dec_cfg.extend_from_slice(&[0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    dec_cfg.extend_from_slice(&dec_spec);
    let sl_cfg = [0x06, 0x01, 0x02];
    let mut es_desc = vec![
        0x03,
        3 + u8::try_from(dec_cfg.len() + sl_cfg.len()).unwrap(),
    ];
    es_desc.extend_from_slice(&[0, 1, 0]); // es_id=1, flags=0
    es_desc.extend_from_slice(&dec_cfg);
    es_desc.extend_from_slice(&sl_cfg);
    let mut esds = vec![0; 4]; // version + flags
    esds.extend_from_slice(&es_desc);

    let mut entry = Vec::new();
    entry.extend_from_slice(&[0; 6]);
    entry.extend_from_slice(&1_u16.to_be_bytes());
    entry.extend_from_slice(&0_u16.to_be_bytes());
    entry.extend_from_slice(&[0; 6]);
    entry.extend_from_slice(&1_u16.to_be_bytes());
    entry.extend_from_slice(&16_u16.to_be_bytes());
    entry.extend_from_slice(&0_u32.to_be_bytes());
    entry.extend_from_slice(&(rate << 16).to_be_bytes());
    entry.extend_from_slice(&mp4_atom(b"esds", &esds));
    let sample_entry = mp4_atom(b"mp4a", &entry);

    // Minimal silent mono AAC-LC frame: SCE(0) + tag(0) + ICS header (max_sfb=0) + TERM(7).
    let mut bw = BitWriterLtr::new();
    bw.write_bits(0, 3); // ID_SCE
    bw.write_bits(0, 4); // tag
    bw.write_bits(0, 8); // global_gain
    bw.write_bits(0, 1); // ics_reserved_bit
    bw.write_bits(0, 2); // window_sequence = ONLY_LONG
    bw.write_bits(0, 1); // window_shape
    bw.write_bits(0, 6); // max_sfb = 0
    bw.write_bits(0, 1); // predictor_data_present = 0
    bw.write_bits(0, 1); // pulse_data_present = 0
    bw.write_bits(0, 1); // tns_data_present = 0
    bw.write_bits(0, 1); // gain_control_data_present = 0
    bw.write_bits(7, 3); // ID_TERM
    let packets = vec![bw.bytes; frames];
    build_m4a(rate, 1, sample_entry, 1024, &packets)
}
