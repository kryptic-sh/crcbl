//! `crcbl crpix` end to end: PNG frames in, a sprite sheet out.

use super::*;

// ---------------------------------------------------------------------------
// `crcbl crpix`
// ---------------------------------------------------------------------------

/// Writes `pixels` as a PNG under `directory` and returns its path.
///
/// `crcbl-golden` is already a dependency of this crate — it is what
/// `screenshot` writes its PNG with — so encoding a fixture costs no new one.
fn write_png(directory: &Path, name: &str, width: u32, height: u32, pixels: Vec<u8>) -> PathBuf {
    let path = directory.join(name);
    crcbl_golden::Image::from_rgba8(width, height, pixels)
        .expect("the fixture's pixels match its size")
        .save_png(&path)
        .expect("the fixture PNG is written");
    path
}

/// Four pixels: transparent, red, green, half-alpha blue.
///
/// The transparent one is `0,0,0,0` deliberately. A tracer folds every fully
/// transparent pixel to one colour whatever RGB it carried, so a fixture with
/// leftover colour under its alpha would not compare equal after the round trip
/// for a reason that has nothing to do with this command.
const FOUR: [u8; 16] = [
    0, 0, 0, 0, //
    255, 0, 0, 255, //
    0, 255, 0, 255, //
    0, 0, 255, 128,
];

/// Reads a written sheet back through the format's own parser.
fn parse_sheet(path: &Path) -> crcbl_sprite::crpix::CrpixArt {
    let text = std::fs::read_to_string(path).expect("the sheet was written");
    crcbl_sprite::crpix::parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

/// The whole point of the command: pixels in, the same pixels out.
///
/// Asserted through `crcbl_sprite::crpix::parse` rather than by eyeballing the
/// text, and on the *pixels* rather than on the file being non-empty — a sheet
/// of the right shape full of the wrong colours would pass any weaker check.
#[test]
fn crpix_round_trips_one_png_to_a_sheet() {
    let temporary = TempDir::new("crpix-one");
    let input = write_png(temporary.path(), "bird-up.png", 2, 2, FOUR.to_vec());
    let output = temporary.path().join("bird.crpix");

    let out = crcbl(
        temporary.path(),
        &["crpix", arg(&input), "-o", arg(&output), "--json"],
    );
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));

    let json = stdout(&out);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(
        json.starts_with(r#"{"ok":true,"command":"crpix""#),
        "{json}"
    );
    assert!(has_field(&json, "width", "2"), "{json}");
    assert!(has_field(&json, "height", "2"), "{json}");
    assert!(has_field(&json, "frames", "1"), "{json}");
    assert!(has_field(&json, "colours", "4"), "{json}");
    assert!(has_field(&json, "names", r#"["bird-up"]"#), "{json}");
    assert!(
        has_field(&json, "path", &json_string(&output)),
        "the path a script picks up is in the object: {json}"
    );

    let art = parse_sheet(&output);
    assert_eq!(art.frames.len(), 1);
    // The documented naming: the file stem, not the file name and not an index.
    assert_eq!(art.frames[0].name, "bird-up");
    assert_eq!(art.frames[0].pixels, FOUR, "the pixels changed");
}

/// Frames come out in the order they were typed, which is the only order a
/// person can control. Asserted on frame 2's *pixels*, not on there being
/// three of them: a reversed or sorted list has three frames too.
#[test]
fn crpix_keeps_the_frames_in_command_line_order() {
    let temporary = TempDir::new("crpix-order");
    // Three 2x2 frames, each a different flat colour, so a frame that ends up
    // in the wrong slot is visible in one comparison.
    let flat = |red: u8, green: u8, blue: u8| [red, green, blue, 255].repeat(4);
    let (red, green, blue) = (flat(255, 0, 0), flat(0, 255, 0), flat(0, 0, 255));
    let up = write_png(temporary.path(), "up.png", 2, 2, red.clone());
    let mid = write_png(temporary.path(), "mid.png", 2, 2, green.clone());
    let down = write_png(temporary.path(), "down.png", 2, 2, blue.clone());
    let output = temporary.path().join("bird.crpix");

    // Deliberately not alphabetical order: `down mid up` is what a sort would
    // produce, so typing `up mid down` makes the two answers different.
    let out = crcbl(
        temporary.path(),
        &["crpix", arg(&up), arg(&mid), arg(&down), "-o", arg(&output)],
    );
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));

    let art = parse_sheet(&output);
    assert_eq!(art.frames.len(), 3);
    let names: Vec<&str> = art.frames.iter().map(|frame| frame.name.as_str()).collect();
    assert_eq!(names, ["up", "mid", "down"]);
    assert_eq!(art.frames[0].pixels, red, "frame 1 is the first input");
    assert_eq!(art.frames[1].pixels, green, "frame 2 is the second input");
    assert_eq!(art.frames[2].pixels, blue, "frame 3 is the third input");
}

/// A sheet whose frames are different sizes is not an animation. The refusal
/// names the *file*, which the library cannot do — it only knows frame names.
#[test]
fn crpix_refuses_frames_of_different_sizes_and_names_the_file() {
    let temporary = TempDir::new("crpix-sizes");
    let small = write_png(temporary.path(), "small.png", 2, 2, FOUR.to_vec());
    let tall = write_png(temporary.path(), "tall.png", 2, 3, vec![0u8; 2 * 3 * 4]);
    let output = temporary.path().join("bird.crpix");

    let out = crcbl(
        temporary.path(),
        &[
            "crpix",
            arg(&small),
            arg(&tall),
            "-o",
            arg(&output),
            "--json",
        ],
    );
    assert_eq!(code(&out), 1, "a well-formed request that cannot be met");

    let json = stdout(&out);
    assert!(
        json.starts_with(r#"{"ok":false,"command":"crpix""#),
        "{json}"
    );
    assert!(
        json.contains(&json_fragment(&tall)),
        "the offender is named: {json}"
    );
    assert!(
        json.contains(&json_fragment(&small)),
        "so is what it disagrees with: {json}"
    );
    assert!(json.contains("2x3"), "its own size: {json}");
    assert!(json.contains("2x2"), "and the expected one: {json}");
    assert!(
        !output.exists(),
        "nothing may be written when the inputs are refused"
    );
}

/// Two inputs whose stems collide would be two frames with one name, which a
/// clip could not tell apart. Both paths are named, because the stem they share
/// is the one thing that does not distinguish them.
#[test]
fn crpix_refuses_two_inputs_whose_stems_collide() {
    let temporary = TempDir::new("crpix-dupe");
    let left = temporary.path().join("left");
    let right = temporary.path().join("right");
    std::fs::create_dir_all(&left).expect("a directory");
    std::fs::create_dir_all(&right).expect("a directory");
    let one = write_png(&left, "bird.png", 2, 2, FOUR.to_vec());
    let two = write_png(&right, "bird.png", 2, 2, FOUR.to_vec());
    let output = temporary.path().join("bird.crpix");

    let out = crcbl(
        temporary.path(),
        &["crpix", arg(&one), arg(&two), "-o", arg(&output)],
    );
    assert_eq!(code(&out), 1);
    let message = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(message.contains(arg(&one)), "{message}");
    assert!(message.contains(arg(&two)), "{message}");
    assert!(message.contains("bird"), "{message}");
    assert!(!output.exists());
}

/// A photograph is refused with the library's own reason. What is under test as
/// much as the message is the exit code: 1, not 101, so this is a failure and
/// not a panic escaping through `main`.
#[test]
fn crpix_refuses_art_with_more_colours_than_a_palette_holds() {
    let temporary = TempDir::new("crpix-colours");
    let count = crcbl_sprite::trace::MAX_COLOURS + 88;
    let mut pixels = Vec::with_capacity(count * 4);
    for index in 0..count {
        pixels.extend_from_slice(&[(index % 256) as u8, (index / 256) as u8, 11, 255]);
    }
    let photo = write_png(temporary.path(), "photo.png", count as u32, 1, pixels);
    let output = temporary.path().join("photo.crpix");

    let out = crcbl(
        temporary.path(),
        &["crpix", arg(&photo), "-o", arg(&output), "--json"],
    );
    assert_eq!(code(&out), 1, "a refusal, not a panic");
    let json = stdout(&out);
    assert!(
        json.starts_with(r#"{"ok":false,"command":"crpix""#),
        "{json}"
    );
    assert!(
        json.contains(&crcbl_sprite::trace::MAX_COLOURS.to_string()),
        "the library's own limit is quoted: {json}"
    );
    assert!(
        json.contains("photograph"),
        "and its own explanation: {json}"
    );
    assert!(!output.exists());
}

/// Input that is not readable art fails as a command failure with the CLI's
/// error shape, rather than a panic or a bare exit code.
#[test]
fn crpix_fails_cleanly_on_a_missing_file_and_on_a_file_that_is_not_a_png() {
    let temporary = TempDir::new("crpix-bad");
    let missing = temporary.path().join("nowhere.png");
    let impostor = temporary.path().join("impostor.png");
    std::fs::write(&impostor, b"I am a text file wearing a hat").expect("the impostor");
    // A third input whose *name* holds a backslash, which Unix allows in a file
    // name and JSON has to escape. It is what keeps the escaping half of
    // `json_fragment` honest on a platform whose paths have no separators to
    // escape: without it the helper is the identity function here, and the only
    // machine that ever exercises the escape is Windows CI. On Windows the name
    // is read as two components instead and the case degrades into a second
    // missing file, which the CLI still has to name — so the assertion holds
    // either way and needs no `cfg`.
    let escaped = temporary.path().join(r"back\slash.png");
    let output = temporary.path().join("out.crpix");

    for input in [&missing, &impostor, &escaped] {
        let out = crcbl(
            temporary.path(),
            &["crpix", arg(input), "-o", arg(&output), "--json"],
        );
        assert_eq!(code(&out), 1, "{}", input.display());
        let json = stdout(&out);
        assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
        assert!(
            json.starts_with(r#"{"ok":false,"command":"crpix""#),
            "{json}"
        );
        assert!(json.contains(r#""error":"#), "{json}");
        assert!(
            json.contains(&json_fragment(input)),
            "the file is named: {json}"
        );
        assert!(!output.exists(), "{}", input.display());
    }
}

/// The same "never overwrite unless asked" rule `new` follows, for the same
/// reason: a converter pointed at the wrong `-o` must not eat the file.
#[test]
fn crpix_refuses_to_overwrite_its_output_without_force() {
    let temporary = TempDir::new("crpix-force");
    let input = write_png(temporary.path(), "bird.png", 2, 2, FOUR.to_vec());
    let output = temporary.path().join("bird.crpix");
    std::fs::write(&output, "hand-written, and not to be lost").expect("the occupant");

    let args = ["crpix", arg(&input), "-o", arg(&output)];
    let refused = crcbl(temporary.path(), &args);
    assert_eq!(code(&refused), 1, "the second must not silently overwrite");
    let message = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(message.contains("--force"), "{message}");
    assert_eq!(
        std::fs::read_to_string(&output).expect("still there"),
        "hand-written, and not to be lost",
        "the existing file was modified by a run that said it refused"
    );

    let forced = crcbl(
        temporary.path(),
        &["crpix", arg(&input), "-o", arg(&output), "--force"],
    );
    assert_eq!(
        code(&forced),
        0,
        "{}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_eq!(parse_sheet(&output).frames.len(), 1, "it really overwrote");
}

/// Every option the help text advertises has to change the file, or it is a
/// flag that lies. Read back through the parser, not grepped out of the text.
#[test]
fn crpix_writes_the_nine_slice_sample_mode_and_clip_it_was_given() {
    let temporary = TempDir::new("crpix-options");
    let up = write_png(temporary.path(), "up.png", 4, 4, vec![17u8; 4 * 4 * 4]);
    let down = write_png(temporary.path(), "down.png", 4, 4, vec![34u8; 4 * 4 * 4]);
    let output = temporary.path().join("bird.crpix");

    let out = crcbl(
        temporary.path(),
        &[
            "crpix",
            arg(&up),
            arg(&down),
            "-o",
            arg(&output),
            "--nine",
            "1,2,0,1",
            "--sample",
            "smooth",
            "--clip",
            "flap",
            "--hold",
            "6",
        ],
    );
    assert_eq!(code(&out), 0, "{}", String::from_utf8_lossy(&out.stderr));

    let art = parse_sheet(&output);
    assert_eq!(art.nine, Some(crcbl_sprite::NineSlice::new(1, 2, 0, 1)));
    assert_eq!(art.sample, crcbl_sprite::SampleMode::Smooth);
    assert_eq!(art.clips.len(), 1);
    assert_eq!(art.clips[0].name, "flap");
    assert!(art.clips[0].looping);
    // Frame *indices*, resolved by the parser from the names the clip line
    // lists — so this also says the two names it wrote resolve at all.
    assert_eq!(art.clips[0].frames, [0, 1]);
    assert_eq!(art.frames[0].hold, 6, "the clip holds each frame");
    assert_eq!(art.frames[1].hold, 6);
}

/// Insets that overlap leave the centre a negative size, which draws as
/// nothing, and there is no frame to check them against until a PNG has been
/// decoded — so the check cannot live in the parser and has to live here.
///
/// The `.crpix` parser refuses the same thing, which is *why* this asserts on
/// which refusal comes back rather than only on the exit code. Without the
/// command's own check the run still fails, but it fails as "the generated
/// .crpix does not parse, which is a bug in `crcbl crpix`" — telling someone
/// who mistyped a flag that the tool is broken.
#[test]
fn crpix_refuses_a_nine_slice_that_does_not_fit_the_frame() {
    let temporary = TempDir::new("crpix-nine");
    let input = write_png(temporary.path(), "tile.png", 2, 2, FOUR.to_vec());
    let output = temporary.path().join("tile.crpix");

    let out = crcbl(
        temporary.path(),
        &[
            "crpix",
            arg(&input),
            "-o",
            arg(&output),
            "--nine",
            "2,2,0,0",
        ],
    );
    assert_eq!(code(&out), 1);
    let message = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(message.contains("nine-slice"), "{message}");
    assert!(
        message.contains("2x2"),
        "the frame it does not fit: {message}"
    );
    assert!(
        !message.contains("is a bug"),
        "a mistyped flag must not be reported as the tool's own fault: {message}"
    );
    assert!(!output.exists());
}
