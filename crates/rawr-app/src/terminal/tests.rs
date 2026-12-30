use std::io::Write;

use super::{
    FrameStart, FrameWriter, KEPT_FRAME_BYTES, STATUS_CLEAR, TITLE_CLEAR, begin_frame,
    title_sequence,
};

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
    begin_frame(&mut diff_out, FrameStart::Diff).expect("diff frame header");
    diff_out.flush().expect("flush diff header");
    assert_eq!(diff_out.out, b"\x1b[?2026h");

    let mut wake_out = FrameWriter::new(Vec::new());
    begin_frame(&mut wake_out, FrameStart::FullRepaint).expect("wake frame header");
    wake_out.flush().expect("flush wake header");
    assert_eq!(wake_out.out, b"\x1b[?2026h\x1b[2J");
}
