//! What the decoder says, worded as libjpeg words it: players and modders see
//! these lines in the console.
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    // Errors: there is no picture, or no more of it.
    BadComponentId(i32),
    BadHuffmanTable,
    BadLength,
    BadMcuSize,
    BadPrecision(i32),
    BadProgression {
        ss: u8,
        se: u8,
        ah: u8,
        al: u8,
    },
    BadSampling,
    ComponentCount(i32),
    Conversion,
    DacIndex(i32),
    DacValue(i32),
    DhtIndex(i32),
    DqtIndex(i32),
    EmptyImage,
    EoiExpected,
    FractionalSampling,
    ImageTooBig,
    NoArithmeticTable(i32),
    NoHuffmanTable(i32),
    NoImage,
    NoQuantTable(i32),
    NoSoi(u8, u8),
    OutOfMemory,
    SofBefore(&'static str),
    SofDuplicate,
    SofNoSos,
    SofUnsupported(u8),
    SoiDuplicate,
    UnknownMarker(u8),
    /// jpeg-9's blocks of other sizes than 8 by 8 ("SmartScale"), which no
    /// pack uses. libjpeg decodes them; this decoder refuses them.
    BlockSize(u8),
    // Warnings: the picture is still made.
    AdobeTransform(u8),
    BadArithmeticCode,
    BogusProgression {
        component: usize,
        coefficient: usize,
    },
    ExtraneousData {
        bytes: u32,
        marker: u8,
    },
    HitMarker,
    BadHuffmanCode,
    JfifRevision(u8, u8),
    Eof,
    MustResync {
        marker: u8,
        wanted: u8,
    },
    NotSequential,
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        use Message::*;
        match *self {
            BadComponentId(id) => write!(f, "Invalid component ID {id} in SOS"),
            BadHuffmanTable => f.write_str("Bogus Huffman table definition"),
            BadLength => f.write_str("Bogus marker length"),
            BadMcuSize => f.write_str("Sampling factors too large for interleaved scan"),
            BadPrecision(bits) => write!(f, "Unsupported JPEG data precision {bits}"),
            BadProgression { ss, se, ah, al } => {
                write!(
                    f,
                    "Invalid progressive parameters Ss={ss} Se={se} Ah={ah} Al={al}"
                )
            }
            BadSampling => f.write_str("Bogus sampling factors"),
            ComponentCount(count) => write!(f, "Too many color components: {count}, max 10"),
            Conversion => f.write_str("Unsupported color conversion request"),
            DacIndex(index) => write!(f, "Bogus DAC index {index}"),
            DacValue(value) => write!(f, "Bogus DAC value 0x{value:x}"),
            DhtIndex(index) => write!(f, "Bogus DHT index {index}"),
            DqtIndex(index) => write!(f, "Bogus DQT index {index}"),
            EmptyImage => f.write_str("Empty JPEG image (DNL not supported)"),
            EoiExpected => f.write_str("Didn't expect more than one scan"),
            FractionalSampling => f.write_str("Fractional sampling not implemented yet"),
            ImageTooBig => f.write_str("Maximum supported image dimension is 65500 pixels"),
            NoArithmeticTable(table) => write!(f, "Arithmetic table 0x{table:02x} was not defined"),
            NoHuffmanTable(table) => write!(f, "Huffman table 0x{table:02x} was not defined"),
            NoImage => f.write_str("JPEG datastream contains no image"),
            NoQuantTable(table) => write!(f, "Quantization table 0x{table:02x} was not defined"),
            NoSoi(first, second) => write!(
                f,
                "Not a JPEG file: starts with 0x{first:02x} 0x{second:02x}"
            ),
            OutOfMemory => f.write_str("Insufficient memory (case 4)"),
            SofBefore(marker) => write!(f, "Invalid JPEG file structure: {marker} before SOF"),
            SofDuplicate => f.write_str("Invalid JPEG file structure: two SOF markers"),
            SofNoSos => f.write_str("Invalid JPEG file structure: missing SOS marker"),
            SofUnsupported(marker) => {
                write!(f, "Unsupported JPEG process: SOF type 0x{marker:02x}")
            }
            SoiDuplicate => f.write_str("Invalid JPEG file structure: two SOI markers"),
            UnknownMarker(marker) => write!(f, "Unsupported marker type 0x{marker:02x}"),
            BlockSize(size) => write!(f, "Unsupported JPEG block size {size}x{size}"),
            AdobeTransform(code) => write!(f, "Unknown Adobe color transform code {code}"),
            BadArithmeticCode => f.write_str("Corrupt JPEG data: bad arithmetic code"),
            BogusProgression {
                component,
                coefficient,
            } => write!(
                f,
                "Inconsistent progression sequence for component {component} coefficient {coefficient}"
            ),
            ExtraneousData { bytes, marker } => {
                write!(
                    f,
                    "Corrupt JPEG data: {bytes} extraneous bytes before marker 0x{marker:02x}"
                )
            }
            HitMarker => f.write_str("Corrupt JPEG data: premature end of data segment"),
            BadHuffmanCode => f.write_str("Corrupt JPEG data: bad Huffman code"),
            JfifRevision(major, minor) => write!(
                f,
                "Warning: unknown JFIF revision number {major}.{minor:02}"
            ),
            Eof => f.write_str("Premature end of JPEG file"),
            MustResync { marker, wanted } => {
                write!(
                    f,
                    "Corrupt JPEG data: found marker 0x{marker:02x} instead of RST{wanted}"
                )
            }
            NotSequential => f.write_str("Invalid SOS parameters for sequential JPEG"),
        }
    }
}
