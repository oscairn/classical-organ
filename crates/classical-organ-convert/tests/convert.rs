// SPDX-License-Identifier: AGPL-3.0-or-later
//! Integration tests for GrandOrgue (`.organ`) and Hauptwerk (`.Organ_Hauptwerk_xml`) conversion,
//! including WAV `smpl`/`cue ` parsing, `.osp` packing, security refusals, and full round-trip
//! audio rendering in `classical_organ_core::Engine`.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use classical_organ_convert::{convert_to_dir, wav::Wav, Format, Options};
use classical_organ_core::{Engine, Organ};
use oscairn_sample_io::pack::Decoder;
use oscairn_sample_io::{loader::hex, Pack};
use oscairn_sample_playback::SampleView;

/// Builds a valid RIFF/WAVE file in memory with optional `smpl` loops (inclusive end) and `cue ` markers.
fn make_wav_16(rate: u32, channels: u16, pcm: &[i16], loops: &[(u32, u32)], cues: &[u32]) -> Vec<u8> {
    let mut chunks = Vec::new();
    // fmt chunk
    let byte_rate = rate * u32::from(channels) * 2;
    let block_align = channels * 2;
    chunks.extend_from_slice(b"fmt ");
    chunks.extend_from_slice(&16u32.to_le_bytes());
    chunks.extend_from_slice(&1u16.to_le_bytes()); // PCM
    chunks.extend_from_slice(&channels.to_le_bytes());
    chunks.extend_from_slice(&rate.to_le_bytes());
    chunks.extend_from_slice(&byte_rate.to_le_bytes());
    chunks.extend_from_slice(&block_align.to_le_bytes());
    chunks.extend_from_slice(&16u16.to_le_bytes());

    // data chunk
    let data_len = (pcm.len() * 2) as u32;
    chunks.extend_from_slice(b"data");
    chunks.extend_from_slice(&data_len.to_le_bytes());
    for &s in pcm {
        chunks.extend_from_slice(&s.to_le_bytes());
    }

    // smpl chunk
    if !loops.is_empty() {
        let smpl_len = (36 + loops.len() * 24) as u32;
        chunks.extend_from_slice(b"smpl");
        chunks.extend_from_slice(&smpl_len.to_le_bytes());
        chunks.extend_from_slice(&[0u8; 28]);
        chunks.extend_from_slice(&(loops.len() as u32).to_le_bytes());
        chunks.extend_from_slice(&0u32.to_le_bytes());
        for (i, &(start, end_incl)) in loops.iter().enumerate() {
            chunks.extend_from_slice(&(i as u32).to_le_bytes()); // dwIdentifier
            chunks.extend_from_slice(&0u32.to_le_bytes()); // dwType = forward
            chunks.extend_from_slice(&start.to_le_bytes());
            chunks.extend_from_slice(&end_incl.to_le_bytes());
            chunks.extend_from_slice(&0u32.to_le_bytes()); // fraction
            chunks.extend_from_slice(&0u32.to_le_bytes()); // play count
        }
    }

    // cue chunk
    if !cues.is_empty() {
        let cue_len = (4 + cues.len() * 24) as u32;
        chunks.extend_from_slice(b"cue ");
        chunks.extend_from_slice(&cue_len.to_le_bytes());
        chunks.extend_from_slice(&(cues.len() as u32).to_le_bytes());
        for (i, &pos) in cues.iter().enumerate() {
            chunks.extend_from_slice(&(i as u32 + 1).to_le_bytes());
            chunks.extend_from_slice(&pos.to_le_bytes());
            chunks.extend_from_slice(b"data");
            chunks.extend_from_slice(&0u32.to_le_bytes());
            chunks.extend_from_slice(&0u32.to_le_bytes());
            chunks.extend_from_slice(&pos.to_le_bytes()); // dwSampleOffset
        }
    }

    let mut out = Vec::with_capacity(12 + chunks.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((4 + chunks.len()) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(&chunks);
    out
}

/// Builds a 24-bit PCM WAV or 32-bit IEEE float WAV for decoder testing.
fn make_wav_24(rate: u32, samples: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    let data_len = (samples.len() * 3) as u32;
    let total = 4 + 24 + 8 + data_len;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 3).to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        let b = s.to_le_bytes();
        out.extend_from_slice(&b[0..3]);
    }
    out
}

fn sine_stereo(frames: usize, hz: f64, level: f64) -> Vec<i16> {
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = (level * (std::f64::consts::TAU * hz * i as f64 / 48000.0).sin()) as i16;
        pcm.push(v);
        pcm.push(v);
    }
    pcm
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("organ-conv-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Loads a converted `model.json` + `.osp` pack into `classical_organ_core::Engine`.
fn load_engine(model_json: &Path, pack_path: &Path) -> Engine {
    let text = std::fs::read_to_string(model_json).unwrap();
    let organ = Arc::new(Organ::read(&text).unwrap());
    let pack = Pack::open(pack_path).unwrap();
    let mut decoder = Decoder::new();
    let mut views = Vec::new();
    for id in organ.samples() {
        let mut found = None;
        for (sid, found_rec) in pack.samples() {
            if hex(&sid) == id {
                let rec = found_rec.check().unwrap();
                let info = rec.info();
                let mut pcm = vec![0i16; info.frames as usize * info.channels as usize];
                rec.read(0, &mut pcm, &mut decoder).unwrap();
                found = Some(SampleView::whole(&pcm, info.channels as u8, info.rate as f32).unwrap());
                break;
            }
        }
        views.push(found.unwrap_or_else(|| panic!("sample {id} missing from pack")));
    }
    Engine::new(organ, views, 48000.0).unwrap()
}

fn render_peak(e: &mut Engine, frames: usize) -> f32 {
    let mut left = vec![0.0f32; frames];
    let mut right = vec![0.0f32; frames];
    e.render(&mut left, &mut right);
    left.iter().chain(&right).fold(0.0f32, |m, x| m.max(x.abs()))
}

#[test]
fn grandorgue_odf_converts_and_plays_end_to_end() {
    let root = tmpdir("go");
    let src = root.join("src");
    let out = root.join("out");
    std::fs::create_dir_all(src.join("ranks/principal")).unwrap();
    std::fs::create_dir_all(src.join("ranks/flute")).unwrap();

    // Principal C4 (60): stereo with 2 smpl loops and an embedded cue release at frame 4000
    let mut princ_pcm = sine_stereo(4000, 480.0, 14000.0);
    princ_pcm.extend(sine_stereo(2000, 480.0, 5000.0));
    std::fs::write(
        src.join("ranks/principal/060-C.wav"),
        make_wav_16(48000, 2, &princ_pcm, &[(1000, 1999), (1500, 2999)], &[4000]),
    )
    .unwrap();
    // Separate short & long release tails for C4
    std::fs::write(
        src.join("ranks/principal/060-C-rel-short.wav"),
        make_wav_16(48000, 2, &sine_stereo(2400, 480.0, 3000.0), &[], &[]),
    )
    .unwrap();
    std::fs::write(
        src.join("ranks/principal/060-C-rel-long.wav"),
        make_wav_16(48000, 2, &sine_stereo(4800, 480.0, 6000.0), &[], &[]),
    )
    .unwrap();

    // Swell Flute C4 (60): embedded cue release only
    let mut flute_pcm = sine_stereo(3000, 240.0, 12000.0);
    flute_pcm.extend(sine_stereo(2000, 240.0, 4000.0));
    std::fs::write(src.join("ranks/flute/060-C.wav"), make_wav_16(48000, 2, &flute_pcm, &[(500, 2499)], &[3000]))
        .unwrap();

    let odf = "\
[Organ]
ChurchName=St. Test Chapel
OrganBuilder=Test Builder
RecordingDetails=CC0 synthetic test
HasPedals=Y
NumberOfManuals=2
NumberOfEnclosures=1
NumberOfWindchestGroups=2
NumberOfTremulants=1

[Enclosure001]
Name=Swell Box
AmpMinimumLevel=10

[WindchestGroup001]
Name=Great Chest

[WindchestGroup002]
Name=Swell Chest
NumberOfEnclosures=1
Enclosure001=1
NumberOfTremulants=1
Tremulant001=1

[Tremulant001]
Name=Swell Tremulant
Period=180
AmpModDepth=12

[Manual000]
Name=Pedal
NumberOfStops=1
Stop001=3

[Manual001]
Name=Great
NumberOfStops=1
Stop001=1
NumberOfCouplers=1
Coupler001=1

[Manual002]
Name=Swell
NumberOfStops=1
Stop001=2

[Stop001]
Name=Principal 8'
WindchestGroup=1
FirstMidiNoteNumber=60
NumberOfLogicalPipes=1
HarmonicNumber=8
DefaultToEngaged=Y
Pipe001=ranks\\principal\\060-C.wav
Pipe001ReleaseCount=2
Pipe001Release001=ranks\\principal\\060-C-rel-short.wav
Pipe001Release001MaxKeyPressTime=150
Pipe001Release002=ranks\\principal\\060-C-rel-long.wav
Pipe001Release002MaxKeyPressTime=-1

[Stop002]
Name=Gedackt 8'
WindchestGroup=2
FirstMidiNoteNumber=60
NumberOfLogicalPipes=1
HarmonicNumber=8
DefaultToEngaged=Y
Pipe001=ranks\\flute\\060-C.wav

[Stop003]
Name=Pedal Principal 8'
WindchestGroup=1
FirstMidiNoteNumber=60
NumberOfLogicalPipes=1
HarmonicNumber=8
DefaultToEngaged=Y
Pipe001=REF:001:001:001

[Coupler001]
Name=Swell to Great
DestinationManual=2
DestinationKeyshift=0
DefaultToEngaged=Y

[General001]
Name=General 1

[Panel001]
Name=Extra Panel
";
    let odf_path = src.join("chapel.organ");
    std::fs::write(&odf_path, odf).unwrap();

    let (written, report) = convert_to_dir(&odf_path, &out, None, &Options::default()).unwrap();
    assert_eq!(report.divisions, 3);
    assert_eq!(report.chests, 2);
    assert_eq!(report.enclosures, 1);
    assert_eq!(report.ranks, 3);
    assert_eq!(report.stops, 3);
    assert_eq!(report.couplers, 1);
    assert_eq!(report.tremulants, 1);
    // Deduplicated: 4 unique WAVs (principal attack + 2 releases + flute attack; borrowed pipe shares principal)
    assert_eq!(report.unique_samples, 4);
    assert!(report.warnings.iter().any(|w| w.contains("general piston")));
    assert!(report.warnings.iter().any(|w| w.contains("console panel")));
    assert!(written
        .model_json
        .ends_with("Items/org.oscairn.classical-organ.model/st-test-chapel.oorgan-model/model.json"));
    assert!(written.sample_pack.ends_with("Samples/st-test-chapel.osp"));

    // Round-trip playback in classical_organ_core::Engine!
    let mut engine = load_engine(&written.model_json, &written.sample_pack);
    // Channel 1 (0-indexed: Great) key 60 sounds Principal + coupled Swell Gedackt!
    engine.held[1] = 1u128 << 60;
    let p_open = render_peak(&mut engine, 48000); // 1 full second >> 6000-frame sample (multi-loop sustain!)
    assert!(p_open > 0.1, "expected strong sustained loop audio, got {p_open}");
    assert_eq!(engine.active(), 2, "Great Principal + coupled Swell Gedackt");

    // Release key -> plays release tails, then ends cleanly
    engine.held[1] = 0;
    let p_rel = render_peak(&mut engine, 2400);
    assert!(p_rel > 0.01, "expected release tail audio, got {p_rel}");
    render_peak(&mut engine, 24000);
    assert_eq!(engine.active(), 0);

    // Mono + max-releases=1 option halves PCM size
    let out_mono = root.join("out-mono");
    let mono_opts = Options { mono: true, max_releases: 1, ..Default::default() };
    let (_, mono_report) = convert_to_dir(&odf_path, &out_mono, Some(Format::GrandOrgue), &mono_opts).unwrap();
    assert!(mono_report.pcm_bytes < report.pcm_bytes / 2 + 1024);
}

#[test]
fn hauptwerk_xml_converts_and_plays_end_to_end() {
    let root = tmpdir("hw");
    let src = root.join("src");
    let out = root.join("out");
    std::fs::create_dir_all(src.join("samples")).unwrap();

    let atk = sine_stereo(4000, 480.0, 14000.0);
    let rel = sine_stereo(3000, 480.0, 5000.0);
    std::fs::write(src.join("samples/c4.wav"), make_wav_16(48000, 2, &atk, &[(1000, 3499)], &[])).unwrap();
    std::fs::write(src.join("samples/c4_rel.wav"), make_wav_16(48000, 2, &rel, &[], &[])).unwrap();

    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Hauptwerk>
  <ObjectList ObjectType="_General">
    <General>
      <Name>Synthetic Hauptwerk Positiv</Name>
      <IdentificationName>Synthetic HW Test</IdentificationName>
    </General>
  </ObjectList>
  <ObjectList ObjectType="_Enclosure">
    <Enclosure>
      <EnclosureID>1</EnclosureID>
      <Name>Positiv Box</Name>
      <MinimumAmplitudeLevelDecibels>-18</MinimumAmplitudeLevelDecibels>
    </Enclosure>
  </ObjectList>
  <ObjectList ObjectType="_WindchestGroup">
    <WindchestGroup>
      <WindchestGroupID>1</WindchestGroupID>
      <Name>Main Chest</Name>
      <EnclosureID>1</EnclosureID>
    </WindchestGroup>
  </ObjectList>
  <ObjectList ObjectType="_Division">
    <Division>
      <DivisionID>1</DivisionID>
      <Name>Positiv</Name>
    </Division>
  </ObjectList>
  <ObjectList ObjectType="_Rank">
    <Rank>
      <RankID>10</RankID>
      <Name>Rohrfloete 8'</Name>
      <WindchestGroupID>1</WindchestGroupID>
      <NominalPitchPipeLengthFeet>8</NominalPitchPipeLengthFeet>
    </Rank>
  </ObjectList>
  <ObjectList ObjectType="_Pipe_SoundEngine01">
    <Pipe>
      <PipeID>100</PipeID>
      <RankID>10</RankID>
      <NormalMIDINoteNumber>60</NormalMIDINoteNumber>
      <PitchTuningCents>0</PitchTuningCents>
    </Pipe>
  </ObjectList>
  <ObjectList ObjectType="_Pipe_SoundEngine01_Layer">
    <Layer>
      <LayerID>200</LayerID>
      <PipeID>100</PipeID>
    </Layer>
  </ObjectList>
  <ObjectList ObjectType="_Pipe_SoundEngine01_AttackSample">
    <Attack>
      <LayerID>200</LayerID>
      <Path>samples\c4.wav</Path>
    </Attack>
  </ObjectList>
  <ObjectList ObjectType="_Pipe_SoundEngine01_ReleaseSample">
    <Release>
      <LayerID>200</LayerID>
      <Path>samples\c4_rel.wav</Path>
      <MaxKeyPressTimeMillisecs>-1</MaxKeyPressTimeMillisecs>
    </Release>
  </ObjectList>
  <ObjectList ObjectType="_Stop">
    <Stop>
      <StopID>1</StopID>
      <Name>Rohrfloete 8'</Name>
      <DivisionID>1</DivisionID>
      <DefaultToEngaged>Y</DefaultToEngaged>
    </Stop>
  </ObjectList>
  <ObjectList ObjectType="_StopRank">
    <StopRank>
      <StopID>1</StopID>
      <RankID>10</RankID>
      <KeyShiftSemitones>0</KeyShiftSemitones>
    </StopRank>
  </ObjectList>
  <ObjectList ObjectType="_Tremulant">
    <Tremulant>
      <Name>Positiv Tremulant</Name>
      <WindchestGroupID>1</WindchestGroupID>
      <PeriodMillisecs>200</PeriodMillisecs>
      <AmplitudeModDepth>10</AmplitudeModDepth>
    </Tremulant>
  </ObjectList>
  <ObjectList ObjectType="_Combination">
    <Combination><Name>Piston 1</Name></Combination>
  </ObjectList>
</Hauptwerk>"#;

    let xml_path = src.join("positiv.Organ_Hauptwerk_xml");
    std::fs::write(&xml_path, xml).unwrap();

    let (written, report) = convert_to_dir(&xml_path, &out, None, &Options::default()).unwrap();
    assert_eq!((report.divisions, report.ranks, report.pipes, report.stops, report.tremulants), (1, 1, 1, 1, 1));
    assert_eq!(report.unique_samples, 2);
    assert!(report.warnings.iter().any(|w| w.contains("_Combination")));

    let mut engine = load_engine(&written.model_json, &written.sample_pack);
    engine.held[0] = 1u128 << 60;
    let open_peak = render_peak(&mut engine, 24000);
    assert!(open_peak > 0.1, "expected sustained audio, got {open_peak}");

    // Closing the swell box attenuates the sampled pipe
    engine.controls.shoes[0] = 0.0;
    render_peak(&mut engine, 9600);
    let closed_peak = render_peak(&mut engine, 4800);
    assert!(closed_peak < open_peak * 0.35, "open={open_peak}, closed={closed_peak}");

    engine.held[0] = 0;
    render_peak(&mut engine, 12000);
    assert_eq!(engine.active(), 0);
}

#[test]
fn encrypted_hauptwerk_and_path_traversal_are_refused() {
    let root = tmpdir("sec");
    let out = root.join("out");

    // 1. Encrypted Hauptwerk XML flag
    let enc_xml = root.join("enc.Organ_Hauptwerk_xml");
    std::fs::write(&enc_xml, r#"<Hauptwerk><_General><IsEncrypted>Y</IsEncrypted></_General></Hauptwerk>"#).unwrap();
    let err = convert_to_dir(&enc_xml, &out, None, &Options::default()).unwrap_err();
    assert!(err.contains("encrypted"), "{err}");

    // 2. Encrypted .hbw sample reference
    let hbw_xml = root.join("hbw.Organ_Hauptwerk_xml");
    std::fs::write(
        &hbw_xml,
        r#"<Hauptwerk><_Pipe_SoundEngine01_AttackSample><Path>pipes/060.hbw</Path></_Pipe_SoundEngine01_AttackSample></Hauptwerk>"#,
    )
    .unwrap();
    let err = convert_to_dir(&hbw_xml, &out, None, &Options::default()).unwrap_err();
    assert!(err.contains("encrypted"), "{err}");

    // 3. GrandOrgue path traversal
    let trav = root.join("trav.organ");
    std::fs::write(
        &trav,
        "[Organ]\nNumberOfManuals=1\n[Manual001]\nNumberOfStops=1\nStop001=1\n[Stop001]\nNumberOfLogicalPipes=1\nPipe001=../../etc/passwd\n",
    )
    .unwrap();
    let err = convert_to_dir(&trav, &out, None, &Options::default()).unwrap_err();
    assert!(err.contains("escapes"), "{err}");
}

#[test]
fn wav_24bit_decodes_with_dither() {
    let samples = vec![0, 1 << 22, -(1 << 22), (1 << 23) - 1];
    let bytes = make_wav_24(48000, &samples);
    let wav = Wav::parse(&bytes, false).unwrap();
    assert_eq!((wav.rate, wav.channels, wav.frames()), (48000, 1, 4));
    assert!((wav.pcm[1] - 16384).abs() <= 2, "got {}", wav.pcm[1]);
    assert!((wav.pcm[2] + 16384).abs() <= 2, "got {}", wav.pcm[2]);
}
