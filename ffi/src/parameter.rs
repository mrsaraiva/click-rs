use std::collections::HashSet;
use std::mem::{align_of, size_of, MaybeUninit};
use std::ptr;

use click::{
    argument::ArgumentBuilder, option::OptionBuilder, BoolType, Choice, DateTimeType, FloatRange,
    FloatType, IntRange, IntType, Nargs, ParameterTypeDescriptor, ParameterTypeDescriptorError,
    ParameterTypeKind, ParameterTypeLimits, PathType, StringType, TupleType, UnprocessedType,
    UuidType,
};

use crate::{
    ClickResult, ClickStr, CLICK_ERROR_INVALID_ARGUMENT, CLICK_ERROR_LIMIT_EXCEEDED,
    CLICK_ERROR_NULL_ARGUMENT, CLICK_ERROR_UNSUPPORTED,
};

pub const CLICK_PARAMETER_TYPE_STRING: u16 = 1;
pub const CLICK_PARAMETER_TYPE_UNPROCESSED: u16 = 2;
pub const CLICK_PARAMETER_TYPE_INT: u16 = 3;
pub const CLICK_PARAMETER_TYPE_FLOAT: u16 = 4;
pub const CLICK_PARAMETER_TYPE_BOOL: u16 = 5;
pub const CLICK_PARAMETER_TYPE_UUID: u16 = 6;
pub const CLICK_PARAMETER_TYPE_INT_RANGE: u16 = 7;
pub const CLICK_PARAMETER_TYPE_FLOAT_RANGE: u16 = 8;
pub const CLICK_PARAMETER_TYPE_DATETIME: u16 = 9;
pub const CLICK_PARAMETER_TYPE_CHOICE: u16 = 10;
pub const CLICK_PARAMETER_TYPE_PATH: u16 = 11;
pub const CLICK_PARAMETER_TYPE_TUPLE: u16 = 12;
pub const CLICK_PARAMETER_TYPE_CUSTOM: u16 = 13;
pub const CLICK_PARAMETER_TYPE_EXCLUDED_RESOURCE: u16 = 14;

pub const CLICK_PARAMETER_TYPE_BOUND_MIN: u16 = 1 << 0;
pub const CLICK_PARAMETER_TYPE_BOUND_MAX: u16 = 1 << 1;
pub const CLICK_PARAMETER_TYPE_MIN_OPEN: u16 = 1 << 2;
pub const CLICK_PARAMETER_TYPE_MAX_OPEN: u16 = 1 << 3;
pub const CLICK_PARAMETER_TYPE_CLAMP: u16 = 1 << 4;
pub const CLICK_PARAMETER_TYPE_CASE_SENSITIVE: u16 = 1 << 0;
pub const CLICK_PARAMETER_TYPE_PATH_EXISTS: u16 = 1 << 0;
pub const CLICK_PARAMETER_TYPE_PATH_FILE_OKAY: u16 = 1 << 1;
pub const CLICK_PARAMETER_TYPE_PATH_DIR_OKAY: u16 = 1 << 2;
pub const CLICK_PARAMETER_TYPE_PATH_READABLE: u16 = 1 << 3;
pub const CLICK_PARAMETER_TYPE_PATH_WRITABLE: u16 = 1 << 4;
pub const CLICK_PARAMETER_TYPE_PATH_EXECUTABLE: u16 = 1 << 5;
pub const CLICK_PARAMETER_TYPE_PATH_RESOLVE: u16 = 1 << 6;
pub const CLICK_PARAMETER_TYPE_PATH_ALLOW_DASH: u16 = 1 << 7;

const RANGE_FLAGS: u16 = CLICK_PARAMETER_TYPE_BOUND_MIN
    | CLICK_PARAMETER_TYPE_BOUND_MAX
    | CLICK_PARAMETER_TYPE_MIN_OPEN
    | CLICK_PARAMETER_TYPE_MAX_OPEN
    | CLICK_PARAMETER_TYPE_CLAMP;
const PATH_FLAGS: u16 = CLICK_PARAMETER_TYPE_PATH_EXISTS
    | CLICK_PARAMETER_TYPE_PATH_FILE_OKAY
    | CLICK_PARAMETER_TYPE_PATH_DIR_OKAY
    | CLICK_PARAMETER_TYPE_PATH_READABLE
    | CLICK_PARAMETER_TYPE_PATH_WRITABLE
    | CLICK_PARAMETER_TYPE_PATH_EXECUTABLE
    | CLICK_PARAMETER_TYPE_PATH_RESOLVE
    | CLICK_PARAMETER_TYPE_PATH_ALLOW_DASH;
// `str::to_lowercase` may expand one Unicode scalar to as many as three
// scalars. Four UTF-8 bytes per scalar is the conservative byte bound used for
// the one-pass Choice normalization cache.
const CLICK_PARAMETER_CHOICE_FOLD_EXPANSION: u64 = 12;

pub const CLICK_OPTION_ACTION_VALUE: u16 = 1;
pub const CLICK_OPTION_ACTION_FLAG: u16 = 2;
pub const CLICK_OPTION_ACTION_BOOL_FLAG: u16 = 3;
pub const CLICK_OPTION_ACTION_COUNT: u16 = 4;

pub const CLICK_NARGS_COUNT: u16 = 1;
pub const CLICK_NARGS_VARIADIC: u16 = 2;
pub const CLICK_NARGS_OPTIONAL: u16 = 3;

pub const CLICK_OPTION_INPUT_VERSION: u32 = 1;
pub const CLICK_ARGUMENT_INPUT_VERSION: u32 = 1;

pub const CLICK_PARAMETER_MAX_ARRAY_ITEMS: u64 = 4_096;
pub const CLICK_PARAMETER_TYPE_MAX_DEPTH: u64 = 32;
pub const CLICK_PARAMETER_TYPE_MAX_DESCRIPTORS: u64 = 65_536;
pub const CLICK_PARAMETER_TYPE_MAX_COLLECTION_ITEMS: u64 = 16_384;
pub const CLICK_PARAMETER_TYPE_MAX_STRING_BYTES: u64 = 1024 * 1024;
pub const CLICK_PARAMETER_TYPE_MAX_TOTAL_STRING_BYTES: u64 = 16 * 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickOptionalStr {
    pub present: u8,
    pub reserved: [u8; 7],
    pub value: ClickStr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickOptionalStrArray {
    pub present: u8,
    pub reserved: [u8; 7],
    pub values: *const ClickStr,
    pub values_len: u64,
}

impl Default for ClickOptionalStrArray {
    fn default() -> Self {
        Self {
            present: 0,
            reserved: [0; 7],
            values: ptr::null(),
            values_len: 0,
        }
    }
}

/// Borrowed description of one closed built-in parameter type.
///
/// Every tag has a strict active-field set. Inactive numeric fields, pointers,
/// lengths, flags, and reserved words must be zero. `CUSTOM` and
/// `EXCLUDED_RESOURCE` are recognized stable tags but always return
/// `CLICK_ERROR_UNSUPPORTED`; no Rust converter or resource handle crosses the
/// ABI. Tuple elements are a bounded ordered array of String, Int, Float, or
/// Bool stable tags, matching the executable core tuple registry. Until the
/// explicit filesystem-host ABI lands, Path accepts only lexical paths with
/// both FILE_OKAY and DIR_OKAY set (plus optional ALLOW_DASH); constraints
/// requiring stat/canonicalize return `CLICK_ERROR_UNSUPPORTED`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickParameterTypeInput {
    pub tag: u16,
    pub flags: u16,
    pub reserved0: u32,
    pub integer_min: i64,
    pub integer_max: i64,
    pub float_min_bits: u64,
    pub float_max_bits: u64,
    pub strings: *const ClickStr,
    pub strings_len: u64,
    pub tuple_elements: *const u16,
    pub tuple_elements_len: u64,
    pub reserved: [u64; 4],
}

impl Default for ClickParameterTypeInput {
    fn default() -> Self {
        Self {
            tag: CLICK_PARAMETER_TYPE_STRING,
            flags: 0,
            reserved0: 0,
            integer_min: 0,
            integer_max: 0,
            float_min_bits: 0,
            float_max_bits: 0,
            strings: ptr::null(),
            strings_len: 0,
            tuple_elements: ptr::null(),
            tuple_elements_len: 0,
            reserved: [0; 4],
        }
    }
}

/// One complete atomic option descriptor. All borrowed storage is copied
/// before the target builder is mutated.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickOptionInput {
    pub struct_size: u32,
    pub struct_version: u32,
    pub names: *const ClickStr,
    pub names_len: u64,
    pub dest: ClickOptionalStr,
    pub help: ClickOptionalStr,
    pub default_value: ClickOptionalStr,
    pub envvars: ClickOptionalStrArray,
    pub prompt: ClickOptionalStr,
    pub metavar: ClickOptionalStr,
    pub flag_value: ClickOptionalStr,
    pub type_: ClickParameterTypeInput,
    pub action: u16,
    pub nargs_kind: u16,
    pub required: u8,
    pub multiple: u8,
    pub hidden: u8,
    pub eager: u8,
    pub show_default: u8,
    pub show_envvar: u8,
    pub confirmation_prompt: u8,
    pub hide_input: u8,
    pub reserved0: [u8; 4],
    pub nargs_count: u64,
    pub reserved: [u64; 4],
}

impl Default for ClickOptionInput {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            struct_version: CLICK_OPTION_INPUT_VERSION,
            names: ptr::null(),
            names_len: 0,
            dest: ClickOptionalStr::default(),
            help: ClickOptionalStr::default(),
            default_value: ClickOptionalStr::default(),
            envvars: ClickOptionalStrArray::default(),
            prompt: ClickOptionalStr::default(),
            metavar: ClickOptionalStr::default(),
            flag_value: ClickOptionalStr::default(),
            type_: ClickParameterTypeInput::default(),
            action: CLICK_OPTION_ACTION_VALUE,
            nargs_kind: CLICK_NARGS_COUNT,
            required: 0,
            multiple: 0,
            hidden: 0,
            eager: 0,
            show_default: 0,
            show_envvar: 0,
            confirmation_prompt: 0,
            hide_input: 0,
            reserved0: [0; 4],
            nargs_count: 1,
            reserved: [0; 4],
        }
    }
}

/// One complete atomic positional-argument descriptor.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickArgumentInput {
    pub struct_size: u32,
    pub struct_version: u32,
    pub name: ClickStr,
    pub help: ClickOptionalStr,
    pub default_value: ClickOptionalStr,
    pub envvars: ClickOptionalStrArray,
    pub metavar: ClickOptionalStr,
    pub deprecated: ClickOptionalStr,
    pub type_: ClickParameterTypeInput,
    pub nargs_kind: u16,
    pub reserved0: [u8; 2],
    pub required: u8,
    pub multiple: u8,
    pub hidden: u8,
    pub eager: u8,
    pub expose_value: u8,
    pub reserved1: [u8; 7],
    pub nargs_count: u64,
    pub reserved: [u64; 4],
}

impl Default for ClickArgumentInput {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            struct_version: CLICK_ARGUMENT_INPUT_VERSION,
            name: ClickStr::default(),
            help: ClickOptionalStr::default(),
            default_value: ClickOptionalStr::default(),
            envvars: ClickOptionalStrArray::default(),
            metavar: ClickOptionalStr::default(),
            deprecated: ClickOptionalStr::default(),
            type_: ClickParameterTypeInput::default(),
            nargs_kind: CLICK_NARGS_COUNT,
            reserved0: [0; 2],
            required: 1,
            multiple: 0,
            hidden: 0,
            eager: 0,
            expose_value: 1,
            reserved1: [0; 7],
            nargs_count: 1,
            reserved: [0; 4],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickParameterAbiLayout {
    pub struct_size: u32,
    pub struct_align: u32,
    pub optional_str_size: u32,
    pub optional_str_align: u32,
    pub optional_str_present_offset: u32,
    pub optional_str_reserved_offset: u32,
    pub optional_str_value_offset: u32,
    pub optional_str_array_size: u32,
    pub optional_str_array_align: u32,
    pub optional_str_array_present_offset: u32,
    pub optional_str_array_reserved_offset: u32,
    pub optional_str_array_values_offset: u32,
    pub optional_str_array_values_len_offset: u32,
    pub type_input_size: u32,
    pub type_input_align: u32,
    pub type_input_tag_offset: u32,
    pub type_input_flags_offset: u32,
    pub type_input_reserved0_offset: u32,
    pub type_input_integer_min_offset: u32,
    pub type_input_integer_max_offset: u32,
    pub type_input_float_min_bits_offset: u32,
    pub type_input_float_max_bits_offset: u32,
    pub type_input_strings_offset: u32,
    pub type_input_strings_len_offset: u32,
    pub type_input_tuple_elements_offset: u32,
    pub type_input_tuple_elements_len_offset: u32,
    pub type_input_reserved_offset: u32,
    pub option_input_size: u32,
    pub option_input_align: u32,
    pub option_input_struct_size_offset: u32,
    pub option_input_struct_version_offset: u32,
    pub option_input_names_offset: u32,
    pub option_input_names_len_offset: u32,
    pub option_input_dest_offset: u32,
    pub option_input_help_offset: u32,
    pub option_input_default_value_offset: u32,
    pub option_input_envvars_offset: u32,
    pub option_input_prompt_offset: u32,
    pub option_input_metavar_offset: u32,
    pub option_input_flag_value_offset: u32,
    pub option_input_type_offset: u32,
    pub option_input_action_offset: u32,
    pub option_input_nargs_kind_offset: u32,
    pub option_input_required_offset: u32,
    pub option_input_multiple_offset: u32,
    pub option_input_hidden_offset: u32,
    pub option_input_eager_offset: u32,
    pub option_input_show_default_offset: u32,
    pub option_input_show_envvar_offset: u32,
    pub option_input_confirmation_prompt_offset: u32,
    pub option_input_hide_input_offset: u32,
    pub option_input_reserved0_offset: u32,
    pub option_input_nargs_count_offset: u32,
    pub option_input_reserved_offset: u32,
    pub argument_input_size: u32,
    pub argument_input_align: u32,
    pub argument_input_struct_size_offset: u32,
    pub argument_input_struct_version_offset: u32,
    pub argument_input_name_offset: u32,
    pub argument_input_help_offset: u32,
    pub argument_input_default_value_offset: u32,
    pub argument_input_envvars_offset: u32,
    pub argument_input_metavar_offset: u32,
    pub argument_input_deprecated_offset: u32,
    pub argument_input_type_offset: u32,
    pub argument_input_nargs_kind_offset: u32,
    pub argument_input_reserved0_offset: u32,
    pub argument_input_required_offset: u32,
    pub argument_input_multiple_offset: u32,
    pub argument_input_hidden_offset: u32,
    pub argument_input_eager_offset: u32,
    pub argument_input_expose_value_offset: u32,
    pub argument_input_reserved1_offset: u32,
    pub argument_input_nargs_count_offset: u32,
    pub argument_input_reserved_offset: u32,
}

macro_rules! parameter_field_offset {
    ($ty:ty, $field:ident) => {{
        let value = MaybeUninit::<$ty>::uninit();
        let base = value.as_ptr() as usize;
        // SAFETY: Forming a field address does not read the uninitialized value.
        let field = unsafe { ptr::addr_of!((*value.as_ptr()).$field) as usize };
        u32::try_from(field - base).expect("parameter ABI field offset fits u32")
    }};
}

#[no_mangle]
/// Writes exact sizes, alignments, and field offsets for every parameter input
/// descriptor.
///
/// # Safety
///
/// `out_layout` must point to writable aligned storage for one layout value.
pub unsafe extern "C" fn click_parameter_abi_layout(
    out_layout: *mut ClickParameterAbiLayout,
) -> ClickResult {
    if out_layout.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: Caller supplied writable output storage.
    unsafe { out_layout.write(ClickParameterAbiLayout::default()) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    crate::contain_panic(|| {
        let layout = ClickParameterAbiLayout {
            struct_size: size_of::<ClickParameterAbiLayout>() as u32,
            struct_align: align_of::<ClickParameterAbiLayout>() as u32,
            optional_str_size: size_of::<ClickOptionalStr>() as u32,
            optional_str_align: align_of::<ClickOptionalStr>() as u32,
            optional_str_present_offset: parameter_field_offset!(ClickOptionalStr, present),
            optional_str_reserved_offset: parameter_field_offset!(ClickOptionalStr, reserved),
            optional_str_value_offset: parameter_field_offset!(ClickOptionalStr, value),
            optional_str_array_size: size_of::<ClickOptionalStrArray>() as u32,
            optional_str_array_align: align_of::<ClickOptionalStrArray>() as u32,
            optional_str_array_present_offset: parameter_field_offset!(
                ClickOptionalStrArray,
                present
            ),
            optional_str_array_reserved_offset: parameter_field_offset!(
                ClickOptionalStrArray,
                reserved
            ),
            optional_str_array_values_offset: parameter_field_offset!(
                ClickOptionalStrArray,
                values
            ),
            optional_str_array_values_len_offset: parameter_field_offset!(
                ClickOptionalStrArray,
                values_len
            ),
            type_input_size: size_of::<ClickParameterTypeInput>() as u32,
            type_input_align: align_of::<ClickParameterTypeInput>() as u32,
            type_input_tag_offset: parameter_field_offset!(ClickParameterTypeInput, tag),
            type_input_flags_offset: parameter_field_offset!(ClickParameterTypeInput, flags),
            type_input_reserved0_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                reserved0
            ),
            type_input_integer_min_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                integer_min
            ),
            type_input_integer_max_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                integer_max
            ),
            type_input_float_min_bits_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                float_min_bits
            ),
            type_input_float_max_bits_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                float_max_bits
            ),
            type_input_strings_offset: parameter_field_offset!(ClickParameterTypeInput, strings),
            type_input_strings_len_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                strings_len
            ),
            type_input_tuple_elements_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                tuple_elements
            ),
            type_input_tuple_elements_len_offset: parameter_field_offset!(
                ClickParameterTypeInput,
                tuple_elements_len
            ),
            type_input_reserved_offset: parameter_field_offset!(ClickParameterTypeInput, reserved),
            option_input_size: size_of::<ClickOptionInput>() as u32,
            option_input_align: align_of::<ClickOptionInput>() as u32,
            option_input_struct_size_offset: parameter_field_offset!(ClickOptionInput, struct_size),
            option_input_struct_version_offset: parameter_field_offset!(
                ClickOptionInput,
                struct_version
            ),
            option_input_names_offset: parameter_field_offset!(ClickOptionInput, names),
            option_input_names_len_offset: parameter_field_offset!(ClickOptionInput, names_len),
            option_input_dest_offset: parameter_field_offset!(ClickOptionInput, dest),
            option_input_help_offset: parameter_field_offset!(ClickOptionInput, help),
            option_input_default_value_offset: parameter_field_offset!(
                ClickOptionInput,
                default_value
            ),
            option_input_envvars_offset: parameter_field_offset!(ClickOptionInput, envvars),
            option_input_prompt_offset: parameter_field_offset!(ClickOptionInput, prompt),
            option_input_metavar_offset: parameter_field_offset!(ClickOptionInput, metavar),
            option_input_flag_value_offset: parameter_field_offset!(ClickOptionInput, flag_value),
            option_input_type_offset: parameter_field_offset!(ClickOptionInput, type_),
            option_input_action_offset: parameter_field_offset!(ClickOptionInput, action),
            option_input_nargs_kind_offset: parameter_field_offset!(ClickOptionInput, nargs_kind),
            option_input_required_offset: parameter_field_offset!(ClickOptionInput, required),
            option_input_multiple_offset: parameter_field_offset!(ClickOptionInput, multiple),
            option_input_hidden_offset: parameter_field_offset!(ClickOptionInput, hidden),
            option_input_eager_offset: parameter_field_offset!(ClickOptionInput, eager),
            option_input_show_default_offset: parameter_field_offset!(
                ClickOptionInput,
                show_default
            ),
            option_input_show_envvar_offset: parameter_field_offset!(ClickOptionInput, show_envvar),
            option_input_confirmation_prompt_offset: parameter_field_offset!(
                ClickOptionInput,
                confirmation_prompt
            ),
            option_input_hide_input_offset: parameter_field_offset!(ClickOptionInput, hide_input),
            option_input_reserved0_offset: parameter_field_offset!(ClickOptionInput, reserved0),
            option_input_nargs_count_offset: parameter_field_offset!(ClickOptionInput, nargs_count),
            option_input_reserved_offset: parameter_field_offset!(ClickOptionInput, reserved),
            argument_input_size: size_of::<ClickArgumentInput>() as u32,
            argument_input_align: align_of::<ClickArgumentInput>() as u32,
            argument_input_struct_size_offset: parameter_field_offset!(
                ClickArgumentInput,
                struct_size
            ),
            argument_input_struct_version_offset: parameter_field_offset!(
                ClickArgumentInput,
                struct_version
            ),
            argument_input_name_offset: parameter_field_offset!(ClickArgumentInput, name),
            argument_input_help_offset: parameter_field_offset!(ClickArgumentInput, help),
            argument_input_default_value_offset: parameter_field_offset!(
                ClickArgumentInput,
                default_value
            ),
            argument_input_envvars_offset: parameter_field_offset!(ClickArgumentInput, envvars),
            argument_input_metavar_offset: parameter_field_offset!(ClickArgumentInput, metavar),
            argument_input_deprecated_offset: parameter_field_offset!(
                ClickArgumentInput,
                deprecated
            ),
            argument_input_type_offset: parameter_field_offset!(ClickArgumentInput, type_),
            argument_input_nargs_kind_offset: parameter_field_offset!(
                ClickArgumentInput,
                nargs_kind
            ),
            argument_input_reserved0_offset: parameter_field_offset!(ClickArgumentInput, reserved0),
            argument_input_required_offset: parameter_field_offset!(ClickArgumentInput, required),
            argument_input_multiple_offset: parameter_field_offset!(ClickArgumentInput, multiple),
            argument_input_hidden_offset: parameter_field_offset!(ClickArgumentInput, hidden),
            argument_input_eager_offset: parameter_field_offset!(ClickArgumentInput, eager),
            argument_input_expose_value_offset: parameter_field_offset!(
                ClickArgumentInput,
                expose_value
            ),
            argument_input_reserved1_offset: parameter_field_offset!(ClickArgumentInput, reserved1),
            argument_input_nargs_count_offset: parameter_field_offset!(
                ClickArgumentInput,
                nargs_count
            ),
            argument_input_reserved_offset: parameter_field_offset!(ClickArgumentInput, reserved),
        };
        // SAFETY: Caller supplied the validated writable output storage.
        unsafe { out_layout.write(layout) };
        crate::CLICK_OK
    })
}

#[derive(Debug, Clone)]
pub(crate) enum ParameterTypeSpec {
    String,
    Unprocessed,
    Int,
    Float,
    Bool,
    Uuid,
    IntRange(IntRange),
    FloatRange(FloatRange),
    DateTime(DateTimeType),
    Choice(Choice),
    Path(PathType),
    Tuple(Vec<&'static str>),
}

#[derive(Debug)]
pub(crate) struct OptionSpec {
    pub(crate) names: Vec<String>,
    pub(crate) dest: Option<String>,
    pub(crate) help: Option<String>,
    pub(crate) default_value: Option<String>,
    pub(crate) envvars: Option<Vec<String>>,
    pub(crate) prompt: Option<String>,
    pub(crate) metavar: Option<String>,
    pub(crate) flag_value: Option<String>,
    pub(crate) type_: ParameterTypeSpec,
    pub(crate) action: u16,
    pub(crate) nargs: Nargs,
    pub(crate) required: bool,
    pub(crate) multiple: bool,
    pub(crate) hidden: bool,
    pub(crate) eager: bool,
    pub(crate) show_default: bool,
    pub(crate) show_envvar: bool,
    pub(crate) confirmation_prompt: bool,
    pub(crate) hide_input: bool,
    pub(crate) copied_bytes: u64,
}

#[derive(Debug)]
pub(crate) struct ArgumentSpec {
    pub(crate) name: String,
    pub(crate) help: Option<String>,
    pub(crate) default_value: Option<String>,
    pub(crate) envvars: Option<Vec<String>>,
    pub(crate) metavar: Option<String>,
    pub(crate) deprecated: Option<String>,
    pub(crate) type_: ParameterTypeSpec,
    pub(crate) nargs: Nargs,
    pub(crate) required: bool,
    pub(crate) hidden: bool,
    pub(crate) eager: bool,
    pub(crate) expose_value: bool,
}

impl OptionSpec {
    pub(crate) fn destination_name(&self) -> String {
        if let Some(dest) = &self.dest {
            return dest.clone();
        }
        let source = self
            .names
            .iter()
            .filter(|name| name.starts_with("--"))
            .max_by_key(|name| name.len())
            .or_else(|| self.names.first())
            .expect("validated nonempty option spellings");
        source.trim_start_matches('-').replace('-', "_")
    }

    pub(crate) fn is_help_option_compatible(&self) -> bool {
        self.action == CLICK_OPTION_ACTION_FLAG
            && self.flag_value.as_deref() == Some("true")
            && self.eager
            && !self.required
            && !self.multiple
            && self.default_value.is_none()
            && self.prompt.is_none()
            && matches!(self.nargs, Nargs::Count(1))
    }

    pub(crate) fn build(&self) -> click::ClickOption {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let mut builder = ClickOptionBuilderExt::new_option(&names);
        builder = self.type_.apply_option(builder).nargs(self.nargs);
        match self.action {
            CLICK_OPTION_ACTION_VALUE => {}
            CLICK_OPTION_ACTION_FLAG => {
                builder = builder.flag(self.flag_value.as_deref().expect("validated flag value"));
            }
            CLICK_OPTION_ACTION_BOOL_FLAG => builder = builder.bool_flag(),
            CLICK_OPTION_ACTION_COUNT => builder = builder.count(),
            _ => unreachable!("validated option action"),
        }
        if let Some(value) = &self.dest {
            builder = builder.dest(value);
        }
        if let Some(value) = &self.help {
            builder = builder.help(value);
        }
        if let Some(value) = &self.default_value {
            builder = builder.default(value.clone());
        }
        if let Some(values) = &self.envvars {
            builder = builder.envvars(values.iter().cloned());
        }
        if let Some(value) = &self.prompt {
            builder = builder.prompt(value);
        }
        if let Some(value) = &self.metavar {
            builder = builder.metavar(value);
        }
        if self.required {
            builder = builder.required();
        }
        if self.multiple {
            builder = builder.multiple();
        }
        if self.hidden {
            builder = builder.hidden();
        }
        if self.eager {
            builder = builder.eager();
        }
        if self.show_default {
            builder = builder.show_default();
        }
        if self.show_envvar {
            builder = builder.show_envvar();
        }
        builder = builder
            .confirmation_prompt(self.confirmation_prompt)
            .hide_input(self.hide_input);
        builder.build()
    }
}

// Keeps the only potentially panicking option-name constructor behind a tiny
// private adapter; descriptor validation guarantees this call is infallible.
struct ClickOptionBuilderExt;

impl ClickOptionBuilderExt {
    fn new_option(names: &[&str]) -> OptionBuilder {
        click::ClickOption::new(names)
    }
}

impl ArgumentSpec {
    pub(crate) fn semantic_name(&self) -> &str {
        &self.name
    }

    pub(crate) fn build(&self) -> click::Argument {
        let mut builder = click::Argument::new(&self.name);
        builder = self
            .type_
            .apply_argument(builder)
            .nargs(self.nargs)
            .required(self.required)
            .hidden(self.hidden)
            .eager(self.eager)
            .expose_value(self.expose_value);
        if let Some(value) = &self.help {
            builder = builder.help(value);
        }
        if let Some(value) = &self.default_value {
            builder = builder.default(value.clone());
        }
        if let Some(values) = &self.envvars {
            builder = builder.envvars(values.iter().cloned());
        }
        if let Some(value) = &self.metavar {
            builder = builder.metavar(value);
        }
        if let Some(value) = &self.deprecated {
            builder = builder.deprecated_with_message(value.clone());
        }
        builder.build()
    }
}

impl ParameterTypeSpec {
    fn tuple_arity(&self) -> Option<usize> {
        match self {
            Self::Tuple(elements) => Some(elements.len()),
            _ => None,
        }
    }

    fn is_bool(&self) -> bool {
        matches!(self, Self::Bool)
    }

    fn is_int(&self) -> bool {
        matches!(self, Self::Int)
    }

    pub(crate) fn apply_option(&self, builder: OptionBuilder) -> OptionBuilder {
        match self {
            Self::String => builder.type_(StringType),
            Self::Unprocessed => builder.type_(UnprocessedType),
            Self::Int => builder.type_(IntType),
            Self::Float => builder.type_(FloatType),
            Self::Bool => builder.type_(BoolType),
            Self::Uuid => builder.type_(UuidType),
            Self::IntRange(value) => builder.type_(*value),
            Self::FloatRange(value) => builder.type_(*value),
            Self::DateTime(value) => builder.type_(value.clone()),
            Self::Choice(value) => builder.type_(value.clone()),
            Self::Path(value) => builder.type_(value.clone()),
            Self::Tuple(elements) => builder.type_(
                TupleType::new(elements.iter().copied())
                    .expect("validated nonempty tuple element registry"),
            ),
        }
    }

    pub(crate) fn apply_argument(&self, builder: ArgumentBuilder) -> ArgumentBuilder {
        match self {
            Self::String => builder.type_(StringType),
            Self::Unprocessed => builder.type_(UnprocessedType),
            Self::Int => builder.type_(IntType),
            Self::Float => builder.type_(FloatType),
            Self::Bool => builder.type_(BoolType),
            Self::Uuid => builder.type_(UuidType),
            Self::IntRange(value) => builder.type_(*value),
            Self::FloatRange(value) => builder.type_(*value),
            Self::DateTime(value) => builder.type_(value.clone()),
            Self::Choice(value) => builder.type_(value.clone()),
            Self::Path(value) => builder.type_(value.clone()),
            Self::Tuple(elements) => builder.type_(
                TupleType::new(elements.iter().copied())
                    .expect("validated nonempty tuple element registry"),
            ),
        }
    }
}

#[derive(Default)]
struct TypeBudget {
    descriptors: u64,
    collection_items: u64,
    string_bytes: u64,
}

fn descriptor_error(error: ParameterTypeDescriptorError) -> ClickResult {
    match error {
        ParameterTypeDescriptorError::LimitExceeded { .. }
        | ParameterTypeDescriptorError::InvalidLimit { .. } => CLICK_ERROR_LIMIT_EXCEEDED,
        _ => CLICK_ERROR_INVALID_ARGUMENT,
    }
}

fn neutral_array<T>(pointer: *const T, len: u64) -> bool {
    pointer.is_null() && len == 0
}

fn checked_array_len<T>(pointer: *const T, len: u64, maximum: u64) -> Result<usize, ClickResult> {
    if pointer.is_null() && len != 0 {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    if len > maximum || len > isize::MAX as u64 {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    usize::try_from(len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)
}

fn inactive_scalar_payload(input: ClickParameterTypeInput) -> bool {
    input.integer_min == 0
        && input.integer_max == 0
        && input.float_min_bits == 0
        && input.float_max_bits == 0
        && neutral_array(input.strings, input.strings_len)
        && neutral_array(input.tuple_elements, input.tuple_elements_len)
}

unsafe fn preflight_type(
    input: ClickParameterTypeInput,
    depth: u64,
    limits: ParameterTypeLimits,
    byte_limit: u64,
    budget: &mut TypeBudget,
) -> Result<(), ClickResult> {
    if input.reserved0 != 0 || input.reserved != [0; 4] {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if depth > limits.max_depth {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    budget.descriptors = budget.descriptors.saturating_add(1);
    if budget.descriptors > limits.max_descriptors {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }

    match input.tag {
        CLICK_PARAMETER_TYPE_STRING
        | CLICK_PARAMETER_TYPE_UNPROCESSED
        | CLICK_PARAMETER_TYPE_INT
        | CLICK_PARAMETER_TYPE_FLOAT
        | CLICK_PARAMETER_TYPE_BOOL
        | CLICK_PARAMETER_TYPE_UUID => {
            if input.flags != 0 || !inactive_scalar_payload(input) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_PARAMETER_TYPE_INT_RANGE => {
            if input.flags & !RANGE_FLAGS != 0
                || input.float_min_bits != 0
                || input.float_max_bits != 0
                || !neutral_array(input.strings, input.strings_len)
                || !neutral_array(input.tuple_elements, input.tuple_elements_len)
                || input.flags & CLICK_PARAMETER_TYPE_BOUND_MIN == 0 && input.integer_min != 0
                || input.flags & CLICK_PARAMETER_TYPE_BOUND_MAX == 0 && input.integer_max != 0
            {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_PARAMETER_TYPE_FLOAT_RANGE => {
            if input.flags & !RANGE_FLAGS != 0
                || input.integer_min != 0
                || input.integer_max != 0
                || !neutral_array(input.strings, input.strings_len)
                || !neutral_array(input.tuple_elements, input.tuple_elements_len)
                || input.flags & CLICK_PARAMETER_TYPE_BOUND_MIN == 0 && input.float_min_bits != 0
                || input.flags & CLICK_PARAMETER_TYPE_BOUND_MAX == 0 && input.float_max_bits != 0
            {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_PARAMETER_TYPE_DATETIME | CLICK_PARAMETER_TYPE_CHOICE => {
            let allowed = if input.tag == CLICK_PARAMETER_TYPE_CHOICE {
                CLICK_PARAMETER_TYPE_CASE_SENSITIVE
            } else {
                0
            };
            if input.flags & !allowed != 0
                || input.integer_min != 0
                || input.integer_max != 0
                || input.float_min_bits != 0
                || input.float_max_bits != 0
                || !neutral_array(input.tuple_elements, input.tuple_elements_len)
            {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            let count = checked_array_len(
                input.strings,
                input.strings_len,
                limits.max_collection_items,
            )?;
            if count == 0 {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            budget.collection_items = budget.collection_items.saturating_add(input.strings_len);
            if budget.collection_items > limits.max_collection_items {
                return Err(CLICK_ERROR_LIMIT_EXCEEDED);
            }
            // SAFETY: Public contract requires a readable array for the call.
            let strings = unsafe { std::slice::from_raw_parts(input.strings, count) };
            for view in strings {
                if view.data.is_null() && view.len != 0 {
                    return Err(CLICK_ERROR_NULL_ARGUMENT);
                }
                if view.len > limits.max_string_bytes || view.len > isize::MAX as u64 {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                budget.string_bytes = budget.string_bytes.saturating_add(view.len);
                if budget.string_bytes > limits.max_total_string_bytes
                    || budget.string_bytes > byte_limit
                {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                // SAFETY: The view is finite, readable for this call, and a
                // null empty view is the canonical empty string.
                unsafe { validate_utf8_view(*view)? };
            }
            // Validate collection semantics against borrowed UTF-8 before any
            // owned string payload is allocated.
            if input.tag == CLICK_PARAMETER_TYPE_DATETIME {
                if strings.len() > 64 {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                for (index, view) in strings.iter().copied().enumerate() {
                    // SAFETY: Every view was validated above.
                    let format = unsafe { validate_utf8_view(view)? };
                    if format.is_empty() || !valid_datetime_format(format) {
                        return Err(CLICK_ERROR_INVALID_ARGUMENT);
                    }
                    for prior in &strings[..index] {
                        // SAFETY: Every view was validated above.
                        if unsafe { validate_utf8_view(*prior)? } == format {
                            return Err(CLICK_ERROR_INVALID_ARGUMENT);
                        }
                    }
                }
            } else {
                let case_sensitive = input.flags & CLICK_PARAMETER_TYPE_CASE_SENSITIVE != 0;
                let mut folded_choices = HashSet::with_capacity(strings.len());
                let mut folded_bytes = 0_u64;
                let folded_maximum = limits
                    .max_total_string_bytes
                    .min(byte_limit)
                    .saturating_mul(CLICK_PARAMETER_CHOICE_FOLD_EXPANSION);
                for (index, view) in strings.iter().copied().enumerate() {
                    // SAFETY: Every view was validated above.
                    let choice = unsafe { validate_utf8_view(view)? };
                    if case_sensitive {
                        for prior in &strings[..index] {
                            // SAFETY: Every view was validated above.
                            if unsafe { validate_utf8_view(*prior)? } == choice {
                                return Err(CLICK_ERROR_INVALID_ARGUMENT);
                            }
                        }
                    } else {
                        let folded = choice.to_lowercase();
                        folded_bytes = folded_bytes
                            .checked_add(
                                u64::try_from(folded.len())
                                    .map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?,
                            )
                            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
                        if folded_bytes > folded_maximum {
                            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                        }
                        if !folded_choices.insert(folded) {
                            return Err(CLICK_ERROR_INVALID_ARGUMENT);
                        }
                    }
                }
            }
        }
        CLICK_PARAMETER_TYPE_PATH => {
            if input.flags & !PATH_FLAGS != 0 || !inactive_scalar_payload(input) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            if input.flags
                & (CLICK_PARAMETER_TYPE_PATH_FILE_OKAY | CLICK_PARAMETER_TYPE_PATH_DIR_OKAY)
                == 0
            {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            let requires_host = input.flags
                & (CLICK_PARAMETER_TYPE_PATH_EXISTS
                    | CLICK_PARAMETER_TYPE_PATH_READABLE
                    | CLICK_PARAMETER_TYPE_PATH_WRITABLE
                    | CLICK_PARAMETER_TYPE_PATH_EXECUTABLE
                    | CLICK_PARAMETER_TYPE_PATH_RESOLVE)
                != 0
                || input.flags & CLICK_PARAMETER_TYPE_PATH_FILE_OKAY == 0
                || input.flags & CLICK_PARAMETER_TYPE_PATH_DIR_OKAY == 0;
            if requires_host {
                return Err(CLICK_ERROR_UNSUPPORTED);
            }
        }
        CLICK_PARAMETER_TYPE_TUPLE => {
            if input.flags != 0
                || input.integer_min != 0
                || input.integer_max != 0
                || input.float_min_bits != 0
                || input.float_max_bits != 0
                || !neutral_array(input.strings, input.strings_len)
            {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            let count = checked_array_len(
                input.tuple_elements,
                input.tuple_elements_len,
                limits.max_collection_items,
            )?;
            if count == 0 {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            budget.collection_items = budget
                .collection_items
                .saturating_add(input.tuple_elements_len);
            if budget.collection_items > limits.max_collection_items {
                return Err(CLICK_ERROR_LIMIT_EXCEEDED);
            }
            // SAFETY: Public contract requires a readable array for the call.
            let elements = unsafe { std::slice::from_raw_parts(input.tuple_elements, count) };
            for element in elements {
                if !matches!(
                    *element,
                    CLICK_PARAMETER_TYPE_STRING
                        | CLICK_PARAMETER_TYPE_INT
                        | CLICK_PARAMETER_TYPE_FLOAT
                        | CLICK_PARAMETER_TYPE_BOOL
                ) {
                    return Err(CLICK_ERROR_UNSUPPORTED);
                }
                budget.descriptors = budget.descriptors.saturating_add(1);
                if budget.descriptors > limits.max_descriptors || depth + 1 > limits.max_depth {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
            }
        }
        CLICK_PARAMETER_TYPE_CUSTOM | CLICK_PARAMETER_TYPE_EXCLUDED_RESOURCE => {
            if input.flags != 0 || !inactive_scalar_payload(input) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            return Err(CLICK_ERROR_UNSUPPORTED);
        }
        _ => return Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
    Ok(())
}

fn valid_datetime_format(format: &str) -> bool {
    const YEAR: u16 = 1 << 0;
    const MONTH: u16 = 1 << 1;
    const DAY: u16 = 1 << 2;
    const HOUR: u16 = 1 << 3;
    const MINUTE: u16 = 1 << 4;
    const SECOND: u16 = 1 << 5;
    const FRACTION: u16 = 1 << 6;
    const OFFSET: u16 = 1 << 7;

    let bytes = format.as_bytes();
    let mut directives = 0_u16;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        let Some(directive) = bytes.get(index + 1).copied() else {
            return false;
        };
        index += 2;
        let bit = match directive {
            b'%' => continue,
            b'Y' => YEAR,
            b'm' => MONTH,
            b'd' => DAY,
            b'H' => HOUR,
            b'M' => MINUTE,
            b'S' => SECOND,
            b'f' => FRACTION,
            b'z' => OFFSET,
            _ => return false,
        };
        if directives & bit != 0 {
            return false;
        }
        directives |= bit;
    }
    let has_date = directives & (YEAR | MONTH | DAY) == YEAR | MONTH | DAY;
    let time = directives & (HOUR | MINUTE | SECOND);
    let complete_time = time == HOUR | MINUTE | SECOND;
    let no_time = time == 0;
    let fraction_valid = directives & FRACTION == 0 || directives & SECOND != 0;
    let offset_valid = directives & OFFSET == 0 || complete_time;
    has_date && (complete_time || no_time) && fraction_valid && offset_valid
}

unsafe fn copy_strings(pointer: *const ClickStr, len: u64) -> Result<Vec<String>, ClickResult> {
    let count = usize::try_from(len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
    // SAFETY: The preflight validated the borrowed array.
    let views = unsafe { std::slice::from_raw_parts(pointer, count) };
    views
        .iter()
        .map(|view| {
            // SAFETY: Each view was preflighted and is borrowed for this call.
            unsafe { crate::copy_str(*view) }
        })
        .collect()
}

unsafe fn decode_preflighted(
    input: ClickParameterTypeInput,
) -> Result<(ParameterTypeSpec, ParameterTypeDescriptor), ClickResult> {
    let flags = input.flags;
    let (spec, kind) = match input.tag {
        CLICK_PARAMETER_TYPE_STRING => (ParameterTypeSpec::String, ParameterTypeKind::String),
        CLICK_PARAMETER_TYPE_UNPROCESSED => (
            ParameterTypeSpec::Unprocessed,
            ParameterTypeKind::Unprocessed,
        ),
        CLICK_PARAMETER_TYPE_INT => (ParameterTypeSpec::Int, ParameterTypeKind::Int),
        CLICK_PARAMETER_TYPE_FLOAT => (ParameterTypeSpec::Float, ParameterTypeKind::Float),
        CLICK_PARAMETER_TYPE_BOOL => (ParameterTypeSpec::Bool, ParameterTypeKind::Bool),
        CLICK_PARAMETER_TYPE_UUID => (ParameterTypeSpec::Uuid, ParameterTypeKind::Uuid),
        CLICK_PARAMETER_TYPE_INT_RANGE => {
            let min = (flags & CLICK_PARAMETER_TYPE_BOUND_MIN != 0).then_some(input.integer_min);
            let max = (flags & CLICK_PARAMETER_TYPE_BOUND_MAX != 0).then_some(input.integer_max);
            let min_open = flags & CLICK_PARAMETER_TYPE_MIN_OPEN != 0;
            let max_open = flags & CLICK_PARAMETER_TYPE_MAX_OPEN != 0;
            let clamp = flags & CLICK_PARAMETER_TYPE_CLAMP != 0;
            (
                ParameterTypeSpec::IntRange(IntRange {
                    min,
                    max,
                    min_open,
                    max_open,
                    clamp,
                }),
                ParameterTypeKind::IntRange {
                    min,
                    max,
                    min_open,
                    max_open,
                    clamp,
                },
            )
        }
        CLICK_PARAMETER_TYPE_FLOAT_RANGE => {
            let min = (flags & CLICK_PARAMETER_TYPE_BOUND_MIN != 0)
                .then(|| click::ClickFloat::from_bits(input.float_min_bits));
            let max = (flags & CLICK_PARAMETER_TYPE_BOUND_MAX != 0)
                .then(|| click::ClickFloat::from_bits(input.float_max_bits));
            let min_open = flags & CLICK_PARAMETER_TYPE_MIN_OPEN != 0;
            let max_open = flags & CLICK_PARAMETER_TYPE_MAX_OPEN != 0;
            let clamp = flags & CLICK_PARAMETER_TYPE_CLAMP != 0;
            (
                ParameterTypeSpec::FloatRange(FloatRange {
                    min: min.map(click::ClickFloat::get),
                    max: max.map(click::ClickFloat::get),
                    min_open,
                    max_open,
                    clamp,
                }),
                ParameterTypeKind::FloatRange {
                    min,
                    max,
                    min_open,
                    max_open,
                    clamp,
                },
            )
        }
        CLICK_PARAMETER_TYPE_DATETIME => {
            // SAFETY: Preflight validated every borrowed string view.
            let formats = unsafe { copy_strings(input.strings, input.strings_len)? };
            (
                ParameterTypeSpec::DateTime(DateTimeType::with_formats(formats.iter().cloned())),
                ParameterTypeKind::DateTime { formats },
            )
        }
        CLICK_PARAMETER_TYPE_CHOICE => {
            // SAFETY: Preflight validated every borrowed string view.
            let choices = unsafe { copy_strings(input.strings, input.strings_len)? };
            let case_sensitive = flags & CLICK_PARAMETER_TYPE_CASE_SENSITIVE != 0;
            (
                ParameterTypeSpec::Choice(
                    Choice::new(choices.iter().cloned()).case_sensitive(case_sensitive),
                ),
                ParameterTypeKind::Choice {
                    choices,
                    case_sensitive,
                },
            )
        }
        CLICK_PARAMETER_TYPE_PATH => {
            let exists = flags & CLICK_PARAMETER_TYPE_PATH_EXISTS != 0;
            let file_okay = flags & CLICK_PARAMETER_TYPE_PATH_FILE_OKAY != 0;
            let dir_okay = flags & CLICK_PARAMETER_TYPE_PATH_DIR_OKAY != 0;
            let readable = flags & CLICK_PARAMETER_TYPE_PATH_READABLE != 0;
            let writable = flags & CLICK_PARAMETER_TYPE_PATH_WRITABLE != 0;
            let executable = flags & CLICK_PARAMETER_TYPE_PATH_EXECUTABLE != 0;
            let resolve_path = flags & CLICK_PARAMETER_TYPE_PATH_RESOLVE != 0;
            let allow_dash = flags & CLICK_PARAMETER_TYPE_PATH_ALLOW_DASH != 0;
            (
                ParameterTypeSpec::Path(PathType {
                    exists,
                    file_okay,
                    dir_okay,
                    readable,
                    writable,
                    executable,
                    resolve_path,
                    allow_dash,
                }),
                ParameterTypeKind::Path {
                    exists,
                    file_okay,
                    dir_okay,
                    readable,
                    writable,
                    executable,
                    resolve_path,
                    allow_dash,
                },
            )
        }
        CLICK_PARAMETER_TYPE_TUPLE => {
            let count = usize::try_from(input.tuple_elements_len)
                .map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
            // SAFETY: Preflight validated the tuple-element array and stable tags.
            let children = unsafe { std::slice::from_raw_parts(input.tuple_elements, count) };
            let mut elements = Vec::with_capacity(count);
            let mut kinds = Vec::with_capacity(count);
            for child in children {
                let (name, kind) = match *child {
                    CLICK_PARAMETER_TYPE_STRING => ("string", ParameterTypeKind::String),
                    CLICK_PARAMETER_TYPE_INT => ("int", ParameterTypeKind::Int),
                    CLICK_PARAMETER_TYPE_FLOAT => ("float", ParameterTypeKind::Float),
                    CLICK_PARAMETER_TYPE_BOOL => ("bool", ParameterTypeKind::Bool),
                    _ => return Err(CLICK_ERROR_UNSUPPORTED),
                };
                elements.push(name);
                kinds.push(ParameterTypeDescriptor::try_new(kind).map_err(descriptor_error)?);
            }
            (
                ParameterTypeSpec::Tuple(elements),
                ParameterTypeKind::Tuple { elements: kinds },
            )
        }
        CLICK_PARAMETER_TYPE_CUSTOM | CLICK_PARAMETER_TYPE_EXCLUDED_RESOURCE => {
            return Err(CLICK_ERROR_UNSUPPORTED)
        }
        _ => return Err(CLICK_ERROR_INVALID_ARGUMENT),
    };
    let descriptor = ParameterTypeDescriptor::try_new(kind).map_err(descriptor_error)?;
    Ok((spec, descriptor))
}

/// Preflights the complete borrowed tree before copying any payload.
/// Returns the executable closed type and the exact copied UTF-8 byte count.
pub(crate) unsafe fn decode_parameter_type(
    input: ClickParameterTypeInput,
    byte_limit: u64,
) -> Result<(ParameterTypeSpec, u64), ClickResult> {
    let limits = ParameterTypeLimits::default();
    let mut budget = TypeBudget::default();
    // SAFETY: Caller promises the descriptor tree is borrowed for this call.
    unsafe { preflight_type(input, 0, limits, byte_limit, &mut budget)? };
    // SAFETY: The whole tree has passed structural and finite preflight.
    let (spec, descriptor) = unsafe { decode_preflighted(input)? };
    descriptor.validate(limits).map_err(descriptor_error)?;
    Ok((spec, budget.string_bytes))
}

fn valid_parameter_name(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0') && !value.chars().any(char::is_whitespace)
}

fn valid_option_name(value: &str) -> bool {
    click::option::parse_option_name(value).is_ok()
}

fn checked_bool(value: u8) -> Result<bool, ClickResult> {
    crate::wire_bool(value)
}

fn checked_optional(view: ClickOptionalStr) -> Result<Option<ClickStr>, ClickResult> {
    let present = checked_bool(view.present)?;
    if view.reserved != [0; 7] {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if !present {
        if !view.value.data.is_null() || view.value.len != 0 {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
        return Ok(None);
    }
    if view.value.data.is_null() && view.value.len != 0 {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    Ok(Some(view.value))
}

unsafe fn checked_optional_array<'a>(
    input: ClickOptionalStrArray,
) -> Result<Option<&'a [ClickStr]>, ClickResult> {
    let present = checked_bool(input.present)?;
    if input.reserved != [0; 7] {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if !present {
        if !input.values.is_null() || input.values_len != 0 {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
        return Ok(None);
    }
    let len = checked_array_len(
        input.values,
        input.values_len,
        CLICK_PARAMETER_MAX_ARRAY_ITEMS,
    )?;
    if len == 0 {
        return Ok(Some(&[]));
    }
    // SAFETY: The descriptor contract requires this array to remain readable
    // for the call, and callers consume the borrow before returning.
    Ok(Some(unsafe {
        std::slice::from_raw_parts(input.values, len)
    }))
}

fn preflight_views(views: &[ClickStr], byte_limit: u64) -> Result<u64, ClickResult> {
    let mut bytes = 0_u64;
    for view in views {
        if view.data.is_null() && view.len != 0 {
            return Err(CLICK_ERROR_NULL_ARGUMENT);
        }
        if view.len > crate::CLICK_MAX_BORROWED_BYTES || view.len > isize::MAX as u64 {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
        bytes = bytes
            .checked_add(view.len)
            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
        if bytes > byte_limit {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
    }
    Ok(bytes)
}

unsafe fn validate_utf8_view<'a>(view: ClickStr) -> Result<&'a str, ClickResult> {
    if view.len == 0 {
        return Ok("");
    }
    if view.data.is_null() {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    let len = usize::try_from(view.len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
    // SAFETY: The public descriptor contract guarantees the already-bounded
    // borrowed range is readable for this call.
    let bytes = unsafe { std::slice::from_raw_parts(view.data, len) };
    std::str::from_utf8(bytes).map_err(|_| crate::CLICK_ERROR_INVALID_UTF8)
}

unsafe fn validate_utf8_views(views: &[ClickStr]) -> Result<(), ClickResult> {
    for view in views {
        // SAFETY: The caller completed finite preflight for every view.
        unsafe { validate_utf8_view(*view)? };
    }
    Ok(())
}

struct OptionSemanticViews<'a> {
    names: &'a [ClickStr],
    dest: Option<ClickStr>,
    help: Option<ClickStr>,
    default_value: Option<ClickStr>,
    envvars: Option<&'a [ClickStr]>,
    prompt: Option<ClickStr>,
    metavar: Option<ClickStr>,
    flag_value: Option<ClickStr>,
}

unsafe fn preflight_option_semantics(input: OptionSemanticViews<'_>) -> Result<(), ClickResult> {
    for (index, view) in input.names.iter().copied().enumerate() {
        // SAFETY: The complete direct-view set has passed finite and UTF-8 preflight.
        let name = unsafe { validate_utf8_view(view)? };
        if !valid_option_name(name) || name.contains('\0') {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
        for prior in &input.names[..index] {
            // SAFETY: Same preflighted borrowed set.
            if unsafe { validate_utf8_view(*prior)? } == name {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
    }
    if let Some(view) = input.dest {
        // SAFETY: Same preflighted borrowed set.
        if !valid_parameter_name(unsafe { validate_utf8_view(view)? }) {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
    }
    for view in [
        input.help,
        input.default_value,
        input.prompt,
        input.metavar,
        input.flag_value,
    ]
    .into_iter()
    .flatten()
    {
        // SAFETY: Same preflighted borrowed set.
        if unsafe { validate_utf8_view(view)? }.contains('\0') {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
    }
    if let Some(values) = input.envvars {
        for (index, view) in values.iter().copied().enumerate() {
            // SAFETY: Same preflighted borrowed set.
            let value = unsafe { validate_utf8_view(view)? };
            if value.is_empty() || value.contains('\0') {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            for prior in &values[..index] {
                // SAFETY: Same preflighted borrowed set.
                if unsafe { validate_utf8_view(*prior)? } == value {
                    return Err(CLICK_ERROR_INVALID_ARGUMENT);
                }
            }
        }
    }
    Ok(())
}

unsafe fn preflight_argument_semantics(
    name: ClickStr,
    help: Option<ClickStr>,
    default_value: Option<ClickStr>,
    envvars: Option<&[ClickStr]>,
    metavar: Option<ClickStr>,
    deprecated: Option<ClickStr>,
) -> Result<(), ClickResult> {
    // SAFETY: The complete direct-view set has passed finite and UTF-8 preflight.
    if !valid_parameter_name(unsafe { validate_utf8_view(name)? }) {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    for view in [help, default_value, metavar, deprecated]
        .into_iter()
        .flatten()
    {
        // SAFETY: Same preflighted borrowed set.
        if unsafe { validate_utf8_view(view)? }.contains('\0') {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
    }
    if let Some(values) = envvars {
        for (index, view) in values.iter().copied().enumerate() {
            // SAFETY: Same preflighted borrowed set.
            let value = unsafe { validate_utf8_view(view)? };
            if value.is_empty() || value.contains('\0') {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            for prior in &values[..index] {
                // SAFETY: Same preflighted borrowed set.
                if unsafe { validate_utf8_view(*prior)? } == value {
                    return Err(CLICK_ERROR_INVALID_ARGUMENT);
                }
            }
        }
    }
    Ok(())
}

unsafe fn copy_optional(view: Option<ClickStr>) -> Result<Option<String>, ClickResult> {
    view.map(|value| {
        // SAFETY: Caller completed finite preflight and holds the borrow.
        unsafe { crate::copy_str(value) }
    })
    .transpose()
}

unsafe fn copy_view_array(views: &[ClickStr]) -> Result<Vec<String>, ClickResult> {
    views
        .iter()
        .map(|value| {
            // SAFETY: Caller completed finite preflight and holds the borrow.
            unsafe { crate::copy_str(*value) }
        })
        .collect()
}

fn decode_nargs(kind: u16, count: u64) -> Result<Nargs, ClickResult> {
    match kind {
        CLICK_NARGS_COUNT => {
            if count > i32::MAX as u64 {
                return Err(CLICK_ERROR_LIMIT_EXCEEDED);
            }
            Ok(Nargs::Count(
                usize::try_from(count).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?,
            ))
        }
        CLICK_NARGS_VARIADIC if count == 0 => Ok(Nargs::Variadic),
        CLICK_NARGS_OPTIONAL if count == 0 => Ok(Nargs::Optional),
        CLICK_NARGS_VARIADIC | CLICK_NARGS_OPTIONAL => Err(CLICK_ERROR_INVALID_ARGUMENT),
        _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
}

/// Decode an atomic option descriptor without mutating a graph builder.
pub(crate) unsafe fn decode_option(
    input: ClickOptionInput,
    byte_limit: u64,
) -> Result<(OptionSpec, u64), ClickResult> {
    if input.struct_size != std::mem::size_of::<ClickOptionInput>() as u32
        || input.struct_version != CLICK_OPTION_INPUT_VERSION
        || input.reserved0 != [0; 4]
        || input.reserved != [0; 4]
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    let name_count = checked_array_len(
        input.names,
        input.names_len,
        CLICK_PARAMETER_MAX_ARRAY_ITEMS,
    )?;
    if name_count == 0 {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    // SAFETY: The descriptor contract keeps the bounded array readable.
    let name_views = unsafe { std::slice::from_raw_parts(input.names, name_count) };
    let dest = checked_optional(input.dest)?;
    let help = checked_optional(input.help)?;
    let default_value = checked_optional(input.default_value)?;
    // SAFETY: The returned borrow is used only in this decoder call.
    let envvars = unsafe { checked_optional_array(input.envvars)? };
    let prompt = checked_optional(input.prompt)?;
    let metavar = checked_optional(input.metavar)?;
    let flag_value = checked_optional(input.flag_value)?;

    let mut views = Vec::with_capacity(name_views.len() + envvars.map_or(0, <[ClickStr]>::len) + 6);
    views.extend_from_slice(name_views);
    views.extend(dest);
    views.extend(help);
    views.extend(default_value);
    if let Some(values) = envvars {
        views.extend_from_slice(values);
    }
    views.extend(prompt);
    views.extend(metavar);
    views.extend(flag_value);
    let direct_bytes = preflight_views(&views, byte_limit)?;
    // SAFETY: Every direct view passed finite preflight above. Validate the
    // complete borrowed set before allocating any owned payload.
    unsafe { validate_utf8_views(&views)? };
    // SAFETY: All direct string views are finite, UTF-8, and borrowed for this call.
    unsafe {
        preflight_option_semantics(OptionSemanticViews {
            names: name_views,
            dest,
            help,
            default_value,
            envvars,
            prompt,
            metavar,
            flag_value,
        })?
    };
    // SAFETY: The full type tree is borrowed for this call and receives only
    // the remaining graph byte budget.
    let (type_, type_bytes) =
        unsafe { decode_parameter_type(input.type_, byte_limit.saturating_sub(direct_bytes))? };

    let required = checked_bool(input.required)?;
    let multiple = checked_bool(input.multiple)?;
    let hidden = checked_bool(input.hidden)?;
    let eager = checked_bool(input.eager)?;
    let show_default = checked_bool(input.show_default)?;
    let show_envvar = checked_bool(input.show_envvar)?;
    let confirmation_prompt = checked_bool(input.confirmation_prompt)?;
    let hide_input = checked_bool(input.hide_input)?;
    let nargs = decode_nargs(input.nargs_kind, input.nargs_count)?;
    if type_
        .tuple_arity()
        .is_some_and(|arity| !matches!(nargs, Nargs::Count(count) if count == arity))
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if multiple && type_.tuple_arity().is_some() {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    match input.action {
        CLICK_OPTION_ACTION_VALUE => {
            if flag_value.is_some() {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_OPTION_ACTION_FLAG => {
            if flag_value.is_none() || multiple || !matches!(nargs, Nargs::Count(1)) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_OPTION_ACTION_BOOL_FLAG => {
            if flag_value.is_some() || multiple || !matches!(nargs, Nargs::Count(1)) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            if !type_.is_bool() {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        CLICK_OPTION_ACTION_COUNT => {
            if flag_value.is_some() || multiple || !matches!(nargs, Nargs::Count(1)) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
            if !type_.is_int() {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
        _ => return Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
    if (confirmation_prompt || hide_input) && prompt.is_none() {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }

    // SAFETY: All direct views passed finite preflight.
    let names = unsafe { copy_view_array(name_views)? };
    if names.iter().any(|name| !valid_option_name(name)) {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    for (index, name) in names.iter().enumerate() {
        if names[..index].contains(name) {
            return Err(CLICK_ERROR_INVALID_ARGUMENT);
        }
    }
    // SAFETY: All optional views passed finite preflight.
    let dest = unsafe { copy_optional(dest)? };
    if dest
        .as_deref()
        .is_some_and(|value| !valid_parameter_name(value))
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    // SAFETY: All remaining views passed finite preflight.
    let help = unsafe { copy_optional(help)? };
    let default_value = unsafe { copy_optional(default_value)? };
    let envvars = envvars
        .map(|values| {
            // SAFETY: Every array element passed finite preflight.
            unsafe { copy_view_array(values) }
        })
        .transpose()?;
    let prompt = unsafe { copy_optional(prompt)? };
    let metavar = unsafe { copy_optional(metavar)? };
    let flag_value = unsafe { copy_optional(flag_value)? };
    if names.iter().any(|value| value.contains('\0'))
        || dest.as_deref().is_some_and(|value| value.contains('\0'))
        || help.as_deref().is_some_and(|value| value.contains('\0'))
        || default_value
            .as_deref()
            .is_some_and(|value| value.contains('\0'))
        || envvars.as_ref().is_some_and(|values| {
            values
                .iter()
                .any(|value| value.is_empty() || value.contains('\0'))
        })
        || prompt.as_deref().is_some_and(|value| value.contains('\0'))
        || metavar.as_deref().is_some_and(|value| value.contains('\0'))
        || flag_value
            .as_deref()
            .is_some_and(|value| value.contains('\0'))
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if let Some(values) = &envvars {
        for (index, value) in values.iter().enumerate() {
            if values[..index].contains(value) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
    }

    let copied_bytes = direct_bytes + type_bytes;
    let spec = OptionSpec {
        names,
        dest,
        help,
        default_value,
        envvars,
        prompt,
        metavar,
        flag_value,
        type_,
        action: input.action,
        nargs,
        required,
        multiple,
        hidden,
        eager,
        show_default,
        show_envvar,
        confirmation_prompt,
        hide_input,
        copied_bytes,
    };
    let value = spec.build();
    value
        .config
        .validate()
        .map_err(|_| CLICK_ERROR_INVALID_ARGUMENT)?;
    Ok((spec, copied_bytes))
}

/// Decode an atomic positional-argument descriptor without mutating a graph
/// builder.
pub(crate) unsafe fn decode_argument(
    input: ClickArgumentInput,
    byte_limit: u64,
) -> Result<(ArgumentSpec, u64), ClickResult> {
    if input.struct_size != std::mem::size_of::<ClickArgumentInput>() as u32
        || input.struct_version != CLICK_ARGUMENT_INPUT_VERSION
        || input.reserved0 != [0; 2]
        || input.reserved1 != [0; 7]
        || input.reserved != [0; 4]
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    let help = checked_optional(input.help)?;
    let default_value = checked_optional(input.default_value)?;
    // SAFETY: The returned borrow is used only during this decoder call.
    let envvars = unsafe { checked_optional_array(input.envvars)? };
    let metavar = checked_optional(input.metavar)?;
    let deprecated = checked_optional(input.deprecated)?;
    let mut views = Vec::with_capacity(envvars.map_or(0, <[ClickStr]>::len) + 5);
    views.push(input.name);
    views.extend(help);
    views.extend(default_value);
    if let Some(values) = envvars {
        views.extend_from_slice(values);
    }
    views.extend(metavar);
    views.extend(deprecated);
    let direct_bytes = preflight_views(&views, byte_limit)?;
    // SAFETY: Every direct view passed finite preflight above. Validate the
    // complete borrowed set before allocating any owned payload.
    unsafe { validate_utf8_views(&views)? };
    // SAFETY: All direct string views are finite, UTF-8, and borrowed for this call.
    unsafe {
        preflight_argument_semantics(
            input.name,
            help,
            default_value,
            envvars,
            metavar,
            deprecated,
        )?
    };
    // SAFETY: The complete tree is borrowed for this call.
    let (type_, type_bytes) =
        unsafe { decode_parameter_type(input.type_, byte_limit.saturating_sub(direct_bytes))? };
    let required = checked_bool(input.required)?;
    let multiple = checked_bool(input.multiple)?;
    let hidden = checked_bool(input.hidden)?;
    let eager = checked_bool(input.eager)?;
    let expose_value = checked_bool(input.expose_value)?;
    let nargs = decode_nargs(input.nargs_kind, input.nargs_count)?;
    if type_
        .tuple_arity()
        .is_some_and(|arity| !matches!(nargs, Nargs::Count(count) if count == arity))
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if multiple != matches!(nargs, Nargs::Variadic) {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }

    // SAFETY: Every view passed finite preflight.
    let name = unsafe { crate::copy_str(input.name)? };
    let help = unsafe { copy_optional(help)? };
    let default_value = unsafe { copy_optional(default_value)? };
    let envvars = envvars
        .map(|values| {
            // SAFETY: Every array element passed finite preflight.
            unsafe { copy_view_array(values) }
        })
        .transpose()?;
    let metavar = unsafe { copy_optional(metavar)? };
    let deprecated = unsafe { copy_optional(deprecated)? };
    if !valid_parameter_name(&name)
        || help.as_deref().is_some_and(|value| value.contains('\0'))
        || default_value
            .as_deref()
            .is_some_and(|value| value.contains('\0'))
        || envvars.as_ref().is_some_and(|values| {
            values
                .iter()
                .any(|value| value.is_empty() || value.contains('\0'))
        })
        || metavar.as_deref().is_some_and(|value| value.contains('\0'))
        || deprecated
            .as_deref()
            .is_some_and(|value| value.contains('\0'))
    {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if let Some(values) = &envvars {
        for (index, value) in values.iter().enumerate() {
            if values[..index].contains(value) {
                return Err(CLICK_ERROR_INVALID_ARGUMENT);
            }
        }
    }

    let spec = ArgumentSpec {
        name,
        help,
        default_value,
        envvars,
        metavar,
        deprecated,
        type_,
        nargs,
        required,
        hidden,
        eager,
        expose_value,
    };
    let value = spec.build();
    value
        .config
        .validate()
        .map_err(|_| CLICK_ERROR_INVALID_ARGUMENT)?;
    Ok((spec, direct_bytes + type_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use click::Parameter;

    fn view(value: &str) -> ClickStr {
        ClickStr {
            data: value.as_ptr(),
            len: value.len() as u64,
        }
    }

    fn optional(value: &str) -> ClickOptionalStr {
        ClickOptionalStr {
            present: 1,
            value: view(value),
            ..ClickOptionalStr::default()
        }
    }

    #[test]
    fn scalar_range_choice_path_and_tuple_decode() {
        assert_eq!(
            CLICK_PARAMETER_TYPE_MAX_DEPTH,
            ParameterTypeLimits::DEFAULT_MAX_DEPTH
        );
        assert_eq!(
            CLICK_PARAMETER_TYPE_MAX_DESCRIPTORS,
            ParameterTypeLimits::DEFAULT_MAX_DESCRIPTORS
        );
        assert_eq!(
            CLICK_PARAMETER_TYPE_MAX_COLLECTION_ITEMS,
            ParameterTypeLimits::DEFAULT_MAX_COLLECTION_ITEMS
        );
        assert_eq!(
            CLICK_PARAMETER_TYPE_MAX_STRING_BYTES,
            ParameterTypeLimits::DEFAULT_MAX_STRING_BYTES
        );
        assert_eq!(
            CLICK_PARAMETER_TYPE_MAX_TOTAL_STRING_BYTES,
            ParameterTypeLimits::DEFAULT_MAX_TOTAL_STRING_BYTES
        );
        for tag in [
            CLICK_PARAMETER_TYPE_STRING,
            CLICK_PARAMETER_TYPE_UNPROCESSED,
            CLICK_PARAMETER_TYPE_INT,
            CLICK_PARAMETER_TYPE_FLOAT,
            CLICK_PARAMETER_TYPE_BOOL,
            CLICK_PARAMETER_TYPE_UUID,
        ] {
            let input = ClickParameterTypeInput {
                tag,
                ..ClickParameterTypeInput::default()
            };
            assert!(unsafe { decode_parameter_type(input, 1024) }.is_ok());
        }

        let range = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_INT_RANGE,
            flags: CLICK_PARAMETER_TYPE_BOUND_MIN | CLICK_PARAMETER_TYPE_BOUND_MAX,
            integer_min: 1,
            integer_max: 3,
            ..ClickParameterTypeInput::default()
        };
        assert!(unsafe { decode_parameter_type(range, 1024) }.is_ok());

        let choices = [view("red"), view("blue")];
        let choice = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_CHOICE,
            flags: CLICK_PARAMETER_TYPE_CASE_SENSITIVE,
            strings: choices.as_ptr(),
            strings_len: choices.len() as u64,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(unsafe { decode_parameter_type(choice, 1024) }.unwrap().1, 7);

        let path = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_PATH,
            flags: CLICK_PARAMETER_TYPE_PATH_FILE_OKAY | CLICK_PARAMETER_TYPE_PATH_DIR_OKAY,
            ..ClickParameterTypeInput::default()
        };
        assert!(unsafe { decode_parameter_type(path, 1024) }.is_ok());

        let children = [CLICK_PARAMETER_TYPE_STRING, CLICK_PARAMETER_TYPE_INT];
        let tuple = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_TUPLE,
            tuple_elements: children.as_ptr(),
            tuple_elements_len: children.len() as u64,
            ..ClickParameterTypeInput::default()
        };
        assert!(unsafe { decode_parameter_type(tuple, 1024) }.is_ok());
    }

    #[test]
    fn malformed_unsupported_and_limits_are_distinct() {
        let malformed = ClickParameterTypeInput {
            flags: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(malformed, 1024) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        for tag in [
            CLICK_PARAMETER_TYPE_CUSTOM,
            CLICK_PARAMETER_TYPE_EXCLUDED_RESOURCE,
        ] {
            assert_eq!(
                unsafe {
                    decode_parameter_type(
                        ClickParameterTypeInput {
                            tag,
                            ..ClickParameterTypeInput::default()
                        },
                        1024,
                    )
                }
                .unwrap_err(),
                CLICK_ERROR_UNSUPPORTED
            );
        }

        let values = [view("abcd")];
        let choice = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_CHOICE,
            strings: values.as_ptr(),
            strings_len: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(choice, 3) }.unwrap_err(),
            CLICK_ERROR_LIMIT_EXCEEDED
        );
    }

    #[test]
    fn generic_option_and_argument_preserve_complete_semantics() {
        let cwd = click::LogicalCwd::new("/", click::PathFlavor::Posix).unwrap();
        let conversion = click::types::TypeConversionContext::new(&cwd, None, 1024).unwrap();
        let names = [view("--count"), view("-c")];
        let envvars = [view("COUNT"), view("FALLBACK_COUNT")];
        let option = ClickOptionInput {
            names: names.as_ptr(),
            names_len: names.len() as u64,
            dest: optional("total"),
            help: optional("Number of runs"),
            default_value: optional("2"),
            envvars: ClickOptionalStrArray {
                present: 1,
                values: envvars.as_ptr(),
                values_len: envvars.len() as u64,
                ..ClickOptionalStrArray::default()
            },
            metavar: optional("COUNT"),
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_INT_RANGE,
                flags: CLICK_PARAMETER_TYPE_BOUND_MIN | CLICK_PARAMETER_TYPE_BOUND_MAX,
                integer_min: 1,
                integer_max: 5,
                ..ClickParameterTypeInput::default()
            },
            required: 1,
            show_default: 1,
            show_envvar: 1,
            ..ClickOptionInput::default()
        };
        let (spec, bytes) = unsafe { decode_option(option, 4096) }.unwrap();
        assert_eq!(bytes, 53);
        let option = spec.build();
        assert_eq!(option.name(), "total");
        assert_eq!(option.help(), Some("Number of runs"));
        assert_eq!(option.envvar().unwrap(), ["COUNT", "FALLBACK_COUNT"]);
        assert_eq!(option.default.as_deref(), Some("2"));
        assert!(option.required());
        assert!(option.show_default);
        assert!(option.show_envvar);
        assert_eq!(
            option.convert_value("4", conversion).unwrap(),
            click::ClickValue::I64(4)
        );
        assert!(option.convert_value("9", conversion).is_err());

        let argument_choices = [view("red"), view("blue")];
        let argument = ClickArgumentInput {
            name: view("color"),
            help: optional("Selected color"),
            default_value: optional("red"),
            deprecated: optional("use --theme"),
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_CHOICE,
                flags: CLICK_PARAMETER_TYPE_CASE_SENSITIVE,
                strings: argument_choices.as_ptr(),
                strings_len: 2,
                ..ClickParameterTypeInput::default()
            },
            required: 0,
            expose_value: 0,
            ..ClickArgumentInput::default()
        };
        let (spec, _) = unsafe { decode_argument(argument, 4096) }.unwrap();
        let argument = spec.build();
        assert_eq!(argument.name(), "color");
        assert_eq!(argument.help(), Some("Selected color"));
        assert!(!argument.required());
        assert!(!argument.expose_value());
        assert_eq!(
            argument.convert_value("blue", conversion).unwrap(),
            click::ClickValue::String("blue".to_owned())
        );
    }

    #[test]
    fn descriptors_reject_malformed_optional_arrays_actions_and_constraints() {
        let name = [view("--flag")];
        let mut option = ClickOptionInput {
            names: name.as_ptr(),
            names_len: 1,
            ..ClickOptionInput::default()
        };
        option.help.value = view("inactive");
        assert_eq!(
            unsafe { decode_option(option, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        option.help.value = ClickStr::default();
        option.envvars.present = 1;
        option.envvars.values_len = 1;
        assert_eq!(
            unsafe { decode_option(option, 4096) }.unwrap_err(),
            CLICK_ERROR_NULL_ARGUMENT
        );
        option.envvars = ClickOptionalStrArray::default();
        option.action = CLICK_OPTION_ACTION_FLAG;
        assert_eq!(
            unsafe { decode_option(option, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        option.action = CLICK_OPTION_ACTION_VALUE;
        option.struct_version = 2;
        assert_eq!(
            unsafe { decode_option(option, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let bool_flag_with_string = ClickOptionInput {
            names: name.as_ptr(),
            names_len: 1,
            action: CLICK_OPTION_ACTION_BOOL_FLAG,
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { decode_option(bool_flag_with_string, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let count_with_bool = ClickOptionInput {
            names: name.as_ptr(),
            names_len: 1,
            action: CLICK_OPTION_ACTION_COUNT,
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_BOOL,
                ..ClickParameterTypeInput::default()
            },
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { decode_option(count_with_bool, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let tuple_elements = [CLICK_PARAMETER_TYPE_STRING, CLICK_PARAMETER_TYPE_INT];
        let tuple_argument = ClickArgumentInput {
            name: view("pair"),
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_TUPLE,
                tuple_elements: tuple_elements.as_ptr(),
                tuple_elements_len: 2,
                ..ClickParameterTypeInput::default()
            },
            nargs_count: 1,
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe { decode_argument(tuple_argument, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let tuple_option_names = [view("--pair")];
        let repeated_tuple = ClickOptionInput {
            names: tuple_option_names.as_ptr(),
            names_len: 1,
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_TUPLE,
                tuple_elements: tuple_elements.as_ptr(),
                tuple_elements_len: 2,
                ..ClickParameterTypeInput::default()
            },
            nargs_kind: CLICK_NARGS_COUNT,
            nargs_count: 2,
            multiple: 1,
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { decode_option(repeated_tuple, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let path = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_PATH,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(path, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let hosted_path = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_PATH,
            flags: CLICK_PARAMETER_TYPE_PATH_FILE_OKAY
                | CLICK_PARAMETER_TYPE_PATH_DIR_OKAY
                | CLICK_PARAMETER_TYPE_PATH_EXISTS,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(hosted_path, 4096) }.unwrap_err(),
            CLICK_ERROR_UNSUPPORTED
        );
        let bad_range = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_FLOAT_RANGE,
            flags: CLICK_PARAMETER_TYPE_BOUND_MIN
                | CLICK_PARAMETER_TYPE_MIN_OPEN
                | CLICK_PARAMETER_TYPE_CLAMP,
            float_min_bits: 1.0_f64.to_bits(),
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(bad_range, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let unsupported_element = [CLICK_PARAMETER_TYPE_UUID];
        let tuple = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_TUPLE,
            tuple_elements: unsupported_element.as_ptr(),
            tuple_elements_len: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(tuple, 4096) }.unwrap_err(),
            CLICK_ERROR_UNSUPPORTED
        );

        for malformed_type in [
            ClickParameterTypeInput {
                tag: 99,
                ..ClickParameterTypeInput::default()
            },
            ClickParameterTypeInput {
                reserved0: 1,
                ..ClickParameterTypeInput::default()
            },
            ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_DATETIME,
                strings: std::ptr::null(),
                strings_len: 1,
                ..ClickParameterTypeInput::default()
            },
        ] {
            let expected = if malformed_type.strings_len == 1 {
                CLICK_ERROR_NULL_ARGUMENT
            } else {
                CLICK_ERROR_INVALID_ARGUMENT
            };
            assert_eq!(
                unsafe { decode_parameter_type(malformed_type, 4096) }.unwrap_err(),
                expected
            );
        }

        let invalid_utf8 = [0xff];
        let invalid_views = [ClickStr {
            data: invalid_utf8.as_ptr(),
            len: 1,
        }];
        let invalid_choice = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_CHOICE,
            strings: invalid_views.as_ptr(),
            strings_len: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(invalid_choice, 4096) }.unwrap_err(),
            crate::CLICK_ERROR_INVALID_UTF8
        );

        let invalid_format_views = [view("%Q")];
        let invalid_datetime = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_DATETIME,
            strings: invalid_format_views.as_ptr(),
            strings_len: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(invalid_datetime, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let duplicate_choice_views = [view("Alpha"), view("alpha")];
        let duplicate_choice = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_CHOICE,
            strings: duplicate_choice_views.as_ptr(),
            strings_len: 2,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(duplicate_choice, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let oversized_views = [ClickStr {
            data: std::ptr::dangling(),
            len: crate::CLICK_MAX_BORROWED_BYTES + 1,
        }];
        let oversized_choice = ClickParameterTypeInput {
            tag: CLICK_PARAMETER_TYPE_CHOICE,
            strings: oversized_views.as_ptr(),
            strings_len: 1,
            ..ClickParameterTypeInput::default()
        };
        assert_eq!(
            unsafe { decode_parameter_type(oversized_choice, u64::MAX) }.unwrap_err(),
            CLICK_ERROR_LIMIT_EXCEEDED
        );

        let mut malformed_optional = ClickOptionInput {
            names: name.as_ptr(),
            names_len: 1,
            ..ClickOptionInput::default()
        };
        malformed_optional.help.present = 2;
        assert_eq!(
            unsafe { decode_option(malformed_optional, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
        malformed_optional.help.present = 0;
        malformed_optional.help.reserved[0] = 1;
        assert_eq!(
            unsafe { decode_option(malformed_optional, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let malformed_argument = ClickArgumentInput {
            name: view("value"),
            required: 2,
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe { decode_argument(malformed_argument, 4096) }.unwrap_err(),
            CLICK_ERROR_INVALID_ARGUMENT
        );
    }
}
