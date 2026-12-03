use std::io::Write;

use super::{FrameWriter, KEPT_FRAME_BYTES, STATUS_CLEAR, TITLE_CLEAR, title_sequence};

#[test]
fn the_clear_record_matches_the_protocol() {
    assert_eq!(STATUS_CLEAR, b"\x1b]7501;state=clear:id=rawr\x1b\\");
}

#[test]
fn the_title_sequences_match_osc_2() {
    assert_eq!(title_sequence("Fix checkout"), b"\x1b]2;Fix checkout\x07");
    assert_eq!(TITLE_CLEAR, b"\x1b]2;\x07");
}

#[test]
fn a_title_cannot_end_its_own_sequence() {
    assert_eq!(title_sequence("a\u{7}\u{1b}]0;b"), b"\x1b]2;a  ]0;b\x07");
}

#[test]
fn frame_writer_flushes_whole_frame_and_releases_oversized_buffers() {
    let mut writer = FrameWriter::new(Vec::new());
    writer.write_all(b"small frame").expect("buffer write");
    assert!(writer.out.is_empty(), "buffered until flush");
    writer.flush().expect("flush small frame");
    assert_eq!(writer.out, b"small frame");

    let large = vec![b'x'; KEPT_FRAME_BYTES + 1024];
    writer.write_all(&large).expect("buffer large frame");
    writer.flush().expect("flush large frame");
    assert_eq!(writer.buffer.capacity(), 0);
    assert_eq!(writer.out.len(), b"small frame".len() + large.len());
}

#[test]
fn wake_repaint_queues_clear_all_inside_synchronized_update() {
    let mut diff_out = FrameWriter::new(Vec::new());
    super::begin_frame(&mut diff_out, super::FrameStart::Diff).expect("diff frame header");
    diff_out.flush().expect("flush diff header");
    let diff_bytes = String::from_utf8(diff_out.out).expect("utf8 sequences");
    assert!(diff_bytes.contains("\x1b[?2026h"), "{diff_bytes:?}");
    assert!(!diff_bytes.contains("\x1b[2J"), "{diff_bytes:?}");

    let mut wake_out = FrameWriter::new(Vec::new());
    super::begin_frame(&mut wake_out, super::FrameStart::FullRepaint).expect("wake frame header");
    wake_out.flush().expect("flush wake header");
    let wake_bytes = String::from_utf8(wake_out.out).expect("utf8 sequences");
    let sync_at = wake_bytes
        .find("\x1b[?2026h")
        .expect("BeginSynchronizedUpdate emitted");
    let clear_at = wake_bytes.find("\x1b[2J").expect("Clear(All) emitted");
    assert!(sync_at < clear_at, "{wake_bytes:?}");
}
