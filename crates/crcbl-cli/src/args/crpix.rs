//! `crcbl crpix`: its help text, arguments, parser and nine-slice reader.

use super::*;

use crcbl_sprite::{NineSlice, SampleMode};

/// `crcbl crpix --help`.
pub const CRPIX_USAGE: &str = "\
crcbl crpix — convert PNG frames into one .crpix sprite sheet

USAGE:
    crcbl crpix <PNG>... -o <FILE> [OPTIONS]

The images become the sheet's frames, in the order given on the command line,
and every one of them must be the same size — a mismatch names the file rather
than padding it. Each frame is named after its file stem, so `art/bird-up.png`
becomes the frame `bird-up`, and two inputs whose stems collide are an error:
a clip could not tell the two apart. A stem that is empty, is not text, or
carries whitespace, `:` or `#` is refused for the same reason — the format
could not spell it back.

    crcbl crpix up.png mid.png down.png -o bird.crpix --clip flap --hold 6

OPTIONS:
    -o, --output <FILE>   Write the .crpix here. Required; an existing file is
                          left alone unless --force is given.
        --force           Overwrite the output file if it already exists.
        --nine <L,R,T,B>  Nine-slice insets in pixels, left, right, top,
                          bottom. Default: no nine-slice.
        --sample <MODE>   `pixel` (the default) or `smooth`.
        --clip <NAME>     Also write a looping clip named NAME over every
                          frame, in order. Default: no clip.
        --hold <TICKS>    Ticks that clip holds each frame for. Default: 1.
                          Needs --clip, which is the only thing that reads it.
        --json            Emit one JSON object instead of human output.
    -h, --help            Print this text.";

/// `crcbl crpix`.
///
/// The nine-slice and the sample mode are `crcbl_sprite`'s own types rather
/// than a pair of parallel ones: they are exactly what `trace::Options` takes,
/// and a second enum meaning the same thing is a translation layer that can
/// only ever drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrpixArgs {
    /// The PNGs, in frame order. Never empty — the parser requires one.
    pub inputs: Vec<PathBuf>,
    /// Where the `.crpix` goes. Required; there is no default.
    pub output: PathBuf,
    /// Overwrite an existing output file.
    pub force: bool,
    /// Nine-slice insets to write into the sheet.
    pub nine: Option<NineSlice>,
    /// How the sheet asks to be sampled.
    pub sample: SampleMode,
    /// Name of a clip over every frame, in order. `None` writes no clip.
    pub clip: Option<String>,
    /// Ticks that clip holds each frame for. Meaningless without `clip`, which
    /// is why supplying it alone is a bad invocation rather than a no-op.
    pub hold: u32,
    /// Machine-readable output.
    pub json: bool,
}

pub(super) fn parse_crpix(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = CrpixArgs {
        inputs: Vec::new(),
        output: PathBuf::new(),
        force: false,
        nine: None,
        sample: SampleMode::default(),
        clip: None,
        hold: 1,
        json: false,
    };
    let mut output = None;
    // Tracked rather than inferred from `hold != 1`, so `--hold 1 ` without a
    // clip is refused too: it is the same mistake, and reading as accepted
    // teaches that the pair is optional.
    let mut hold_given = false;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(CRPIX_USAGE),
            Some("--json") => parsed.json = true,
            Some("--force") => parsed.force = true,
            // A path, so it stays an `OsString` all the way to `PathBuf`.
            Some("-o" | "--output") => match args.next() {
                Some(value) => output = Some(PathBuf::from(value)),
                None => return bad("--output needs a path"),
            },
            Some("--nine") => {
                let Some(value) = args.next() else {
                    return bad("--nine needs a value");
                };
                match value.to_str().map(parse_insets) {
                    Some(Ok(nine)) => parsed.nine = Some(nine),
                    Some(Err(reason)) => return Invocation::BadUsage(reason),
                    None => {
                        return Invocation::BadUsage(insets_syntax(&value.to_string_lossy()));
                    }
                }
            }
            Some("--sample") => {
                let Some(value) = args.next() else {
                    return bad("--sample needs a value");
                };
                match value.to_str() {
                    Some("pixel") => parsed.sample = SampleMode::Pixel,
                    Some("smooth") => parsed.sample = SampleMode::Smooth,
                    _ => {
                        return Invocation::BadUsage(format!(
                            "unknown sample mode `{}` (known: pixel, smooth)",
                            value.to_string_lossy()
                        ));
                    }
                }
            }
            // A clip name is written into the file as text, so it has to be
            // text, and it has to be text the format can spell back.
            Some("--clip") => match args.next() {
                Some(value) => match value.into_string() {
                    Ok(name) => match check_sheet_name(&name) {
                        Ok(()) => parsed.clip = Some(name),
                        Err(reason) => {
                            return Invocation::BadUsage(format!(
                                "`{name}` is not a usable clip name: {reason}"
                            ));
                        }
                    },
                    Err(value) => return not_text("crpix", "clip name", &value),
                },
                None => return bad("--clip needs a name"),
            },
            // Zero is refused here rather than passed on: `trace` writes the
            // hold only when it is above 1 and the parser refuses `@ 0`, so a
            // zero would be silently read back as 1 — a flag that did nothing.
            Some("--hold") => {
                let Some(value) = args.next() else {
                    return bad("--hold needs a value");
                };
                match value
                    .to_str()
                    .and_then(|text| text.parse::<u32>().ok())
                    .filter(|ticks| *ticks > 0)
                {
                    Some(ticks) => {
                        parsed.hold = ticks;
                        hold_given = true;
                    }
                    None => {
                        return Invocation::BadUsage(format!(
                            "`--hold` expects a whole number of ticks, at least 1; got `{}`",
                            value.to_string_lossy()
                        ));
                    }
                }
            }
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`crpix` has no option `{other}`"));
            }
            // An input PNG. A path, so any bytes a filesystem accepts.
            Some(_) | None => parsed.inputs.push(PathBuf::from(arg)),
        }
    }

    let Some(output) = output else {
        return bad("`crpix` needs an output path (-o <FILE>)");
    };
    if parsed.inputs.is_empty() {
        return bad("`crpix` needs at least one PNG");
    }
    if hold_given && parsed.clip.is_none() {
        return bad(
            "`--hold` is the hold of a clip, and `--clip` is what writes one; pass both or \
             neither",
        );
    }
    parsed.output = output;
    Invocation::Command(Command::Crpix(parsed))
}

/// `L,R,T,B`, in the order [`NineSlice::new`] takes.
///
/// Comma-separated rather than four flags or four positionals because the four
/// numbers are one value: three of them without the fourth is not a nine-slice,
/// and the parser should say so in one message instead of three.
fn parse_insets(raw: &str) -> Result<NineSlice, String> {
    let mut parts = raw.split(',');
    let mut edges = [0u32; 4];
    for edge in &mut edges {
        let Some(Ok(value)) = parts.next().map(str::parse::<u32>) else {
            return Err(insets_syntax(raw));
        };
        *edge = value;
    }
    if parts.next().is_some() {
        return Err(insets_syntax(raw));
    }
    // Whether the insets *fit* is checked once the frame size is known, which
    // is after the first PNG has been decoded. Here there is nothing to check
    // them against.
    Ok(NineSlice::new(edges[0], edges[1], edges[2], edges[3]))
}

fn insets_syntax(raw: &str) -> String {
    format!("`--nine` expects L,R,T,B, e.g. 4,4,4,4; got `{raw}`")
}
