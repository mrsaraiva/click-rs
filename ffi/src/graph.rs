use std::mem::{align_of, size_of, MaybeUninit};
use std::ptr;
use std::sync::Arc;

use click::{
    index_command_graph, Command, CommandConfig, CommandLike, Group, GroupConfig, SnapshotArtifact,
    SnapshotErrorCode, SnapshotLimits,
};

use crate::parameter::{
    decode_argument, decode_option, ArgumentSpec, ClickArgumentInput, ClickOptionInput, OptionSpec,
};
use crate::{
    contain_panic, retain_callback_adapter, CallbackAdapter, ClickBuffer,
    ClickCallbackAdapterHandle, ClickResult, ClickStr, CLICK_ERROR_INVALID_ARGUMENT,
    CLICK_ERROR_INVALID_STATE, CLICK_ERROR_LIMIT_EXCEEDED, CLICK_ERROR_NULL_ARGUMENT,
    CLICK_ERROR_SNAPSHOT, CLICK_OK,
};

pub const CLICK_GRAPH_MAX_PARAMETERS: u64 = 4_096;
pub const CLICK_GRAPH_MAX_CHILDREN: u64 = 4_096;
pub const CLICK_GRAPH_MAX_COPIED_BYTES: u64 = 4 * 1024 * 1024;
pub const CLICK_GRAPH_MAX_NODES: u64 = 65_536;
pub const CLICK_GRAPH_MAX_TOTAL_PARAMETERS: u64 = 65_536;
pub const CLICK_GRAPH_MAX_DEPTH: u64 = 64;
pub const CLICK_GRAPH_MAX_RETAINED_BYTES: u64 = 64 * 1024 * 1024;

pub const CLICK_COMMAND_CONFIG_HELP: u64 = 1 << 0;
pub const CLICK_COMMAND_CONFIG_EPILOG: u64 = 1 << 1;
pub const CLICK_COMMAND_CONFIG_SHORT_HELP: u64 = 1 << 2;
pub const CLICK_COMMAND_CONFIG_OPTIONS_METAVAR: u64 = 1 << 3;
pub const CLICK_COMMAND_CONFIG_DEPRECATED: u64 = 1 << 4;
pub const CLICK_COMMAND_CONFIG_ADD_HELP_OPTION: u64 = 1 << 16;
pub const CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP: u64 = 1 << 17;
pub const CLICK_COMMAND_CONFIG_HIDDEN: u64 = 1 << 18;
pub const CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS: u64 = 1 << 19;
pub const CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS: u64 = 1 << 20;
pub const CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS: u64 = 1 << 21;
const CLICK_COMMAND_CONFIG_MASK: u64 = CLICK_COMMAND_CONFIG_HELP
    | CLICK_COMMAND_CONFIG_EPILOG
    | CLICK_COMMAND_CONFIG_SHORT_HELP
    | CLICK_COMMAND_CONFIG_OPTIONS_METAVAR
    | CLICK_COMMAND_CONFIG_DEPRECATED
    | CLICK_COMMAND_CONFIG_ADD_HELP_OPTION
    | CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP
    | CLICK_COMMAND_CONFIG_HIDDEN
    | CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS
    | CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS
    | CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS;
const CLICK_COMMAND_FLAG_MASK: u64 = CLICK_COMMAND_CONFIG_ADD_HELP_OPTION
    | CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP
    | CLICK_COMMAND_CONFIG_HIDDEN
    | CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS
    | CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS
    | CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS;

pub const CLICK_GROUP_CONFIG_HELP: u64 = 1 << 0;
pub const CLICK_GROUP_CONFIG_EPILOG: u64 = 1 << 1;
pub const CLICK_GROUP_CONFIG_SHORT_HELP: u64 = 1 << 2;
pub const CLICK_GROUP_CONFIG_DEPRECATED: u64 = 1 << 3;
pub const CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR: u64 = 1 << 4;
pub const CLICK_GROUP_CONFIG_ADD_HELP_OPTION: u64 = 1 << 16;
pub const CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP: u64 = 1 << 17;
pub const CLICK_GROUP_CONFIG_HIDDEN: u64 = 1 << 18;
pub const CLICK_GROUP_CONFIG_CHAIN: u64 = 1 << 19;
pub const CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND: u64 = 1 << 20;
pub const CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED: u64 = 1 << 21;
const CLICK_GROUP_CONFIG_MASK: u64 = CLICK_GROUP_CONFIG_HELP
    | CLICK_GROUP_CONFIG_EPILOG
    | CLICK_GROUP_CONFIG_SHORT_HELP
    | CLICK_GROUP_CONFIG_DEPRECATED
    | CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR
    | CLICK_GROUP_CONFIG_ADD_HELP_OPTION
    | CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP
    | CLICK_GROUP_CONFIG_HIDDEN
    | CLICK_GROUP_CONFIG_CHAIN
    | CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND
    | CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED;
const CLICK_GROUP_FLAG_MASK: u64 = CLICK_GROUP_CONFIG_ADD_HELP_OPTION
    | CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP
    | CLICK_GROUP_CONFIG_HIDDEN
    | CLICK_GROUP_CONFIG_CHAIN
    | CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND
    | CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickCommandConfigInput {
    pub present: u64,
    pub flags: u64,
    pub help: ClickStr,
    pub epilog: ClickStr,
    pub short_help: ClickStr,
    pub options_metavar: ClickStr,
    pub deprecated: ClickStr,
    pub reserved: [u64; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickGroupConfigInput {
    pub present: u64,
    pub flags: u64,
    pub help: ClickStr,
    pub epilog: ClickStr,
    pub short_help: ClickStr,
    pub deprecated: ClickStr,
    pub subcommand_metavar: ClickStr,
    pub reserved: [u64; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickCommandRegistrationInput {
    pub name: ClickStr,
    pub aliases: *const ClickStr,
    pub aliases_len: u64,
    pub reserved: [u64; 4],
}

impl Default for ClickCommandRegistrationInput {
    fn default() -> Self {
        Self {
            name: ClickStr::default(),
            aliases: ptr::null(),
            aliases_len: 0,
            reserved: [0; 4],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickGraphAbiLayout {
    pub struct_size: u32,
    pub struct_align: u32,
    pub command_config_size: u32,
    pub command_config_align: u32,
    pub command_config_present_offset: u32,
    pub command_config_flags_offset: u32,
    pub command_config_help_offset: u32,
    pub command_config_epilog_offset: u32,
    pub command_config_short_help_offset: u32,
    pub command_config_options_metavar_offset: u32,
    pub command_config_deprecated_offset: u32,
    pub command_config_reserved_offset: u32,
    pub group_config_size: u32,
    pub group_config_align: u32,
    pub group_config_present_offset: u32,
    pub group_config_flags_offset: u32,
    pub group_config_help_offset: u32,
    pub group_config_epilog_offset: u32,
    pub group_config_short_help_offset: u32,
    pub group_config_deprecated_offset: u32,
    pub group_config_subcommand_metavar_offset: u32,
    pub group_config_reserved_offset: u32,
    pub registration_input_size: u32,
    pub registration_input_align: u32,
    pub registration_input_name_offset: u32,
    pub registration_input_aliases_offset: u32,
    pub registration_input_aliases_len_offset: u32,
    pub registration_input_reserved_offset: u32,
}

macro_rules! graph_field_offset {
    ($ty:ty, $field:ident) => {{
        let value = MaybeUninit::<$ty>::uninit();
        let base = value.as_ptr() as usize;
        // SAFETY: Forming a field address does not read the uninitialized value.
        let field = unsafe { ptr::addr_of!((*value.as_ptr()).$field) as usize };
        u32::try_from(field - base).expect("graph ABI field offset fits u32")
    }};
}

#[no_mangle]
/// Writes exact layouts and offsets for graph-family descriptor structs.
///
/// # Safety
///
/// `out_layout` must point to writable aligned storage for one layout value.
pub unsafe extern "C" fn click_graph_abi_layout(
    out_layout: *mut ClickGraphAbiLayout,
) -> ClickResult {
    if out_layout.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_layout.write(ClickGraphAbiLayout::default()) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        let layout = ClickGraphAbiLayout {
            struct_size: size_of::<ClickGraphAbiLayout>() as u32,
            struct_align: align_of::<ClickGraphAbiLayout>() as u32,
            command_config_size: size_of::<ClickCommandConfigInput>() as u32,
            command_config_align: align_of::<ClickCommandConfigInput>() as u32,
            command_config_present_offset: graph_field_offset!(ClickCommandConfigInput, present),
            command_config_flags_offset: graph_field_offset!(ClickCommandConfigInput, flags),
            command_config_help_offset: graph_field_offset!(ClickCommandConfigInput, help),
            command_config_epilog_offset: graph_field_offset!(ClickCommandConfigInput, epilog),
            command_config_short_help_offset: graph_field_offset!(
                ClickCommandConfigInput,
                short_help
            ),
            command_config_options_metavar_offset: graph_field_offset!(
                ClickCommandConfigInput,
                options_metavar
            ),
            command_config_deprecated_offset: graph_field_offset!(
                ClickCommandConfigInput,
                deprecated
            ),
            command_config_reserved_offset: graph_field_offset!(ClickCommandConfigInput, reserved),
            group_config_size: size_of::<ClickGroupConfigInput>() as u32,
            group_config_align: align_of::<ClickGroupConfigInput>() as u32,
            group_config_present_offset: graph_field_offset!(ClickGroupConfigInput, present),
            group_config_flags_offset: graph_field_offset!(ClickGroupConfigInput, flags),
            group_config_help_offset: graph_field_offset!(ClickGroupConfigInput, help),
            group_config_epilog_offset: graph_field_offset!(ClickGroupConfigInput, epilog),
            group_config_short_help_offset: graph_field_offset!(ClickGroupConfigInput, short_help),
            group_config_deprecated_offset: graph_field_offset!(ClickGroupConfigInput, deprecated),
            group_config_subcommand_metavar_offset: graph_field_offset!(
                ClickGroupConfigInput,
                subcommand_metavar
            ),
            group_config_reserved_offset: graph_field_offset!(ClickGroupConfigInput, reserved),
            registration_input_size: size_of::<ClickCommandRegistrationInput>() as u32,
            registration_input_align: align_of::<ClickCommandRegistrationInput>() as u32,
            registration_input_name_offset: graph_field_offset!(
                ClickCommandRegistrationInput,
                name
            ),
            registration_input_aliases_offset: graph_field_offset!(
                ClickCommandRegistrationInput,
                aliases
            ),
            registration_input_aliases_len_offset: graph_field_offset!(
                ClickCommandRegistrationInput,
                aliases_len
            ),
            registration_input_reserved_offset: graph_field_offset!(
                ClickCommandRegistrationInput,
                reserved
            ),
        };
        // SAFETY: The caller supplied the validated output pointer.
        unsafe { out_layout.write(layout) };
        CLICK_OK
    })
}

struct RegisteredCommandSpec {
    name: String,
    command: Arc<dyn CommandLike>,
}

#[derive(Debug)]
pub struct ClickCommandBuilder {
    name: String,
    help: Option<String>,
    epilog: Option<String>,
    short_help: Option<String>,
    options_metavar: String,
    add_help_option: bool,
    no_args_is_help: bool,
    hidden: bool,
    deprecated: Option<String>,
    allow_extra_args: bool,
    allow_interspersed_args: bool,
    ignore_unknown_options: bool,
    options: Vec<OptionSpec>,
    arguments: Vec<ArgumentSpec>,
    help_option: Option<OptionSpec>,
    callback: Option<Arc<CallbackAdapter>>,
    copied_bytes: u64,
}

pub struct ClickGroupBuilder {
    name: String,
    help: Option<String>,
    epilog: Option<String>,
    short_help: Option<String>,
    hidden: bool,
    deprecated: Option<String>,
    add_help_option: bool,
    no_args_is_help: Option<bool>,
    chain: bool,
    invoke_without_command: bool,
    subcommand_required: Option<bool>,
    subcommand_metavar: Option<String>,
    options: Vec<OptionSpec>,
    arguments: Vec<ArgumentSpec>,
    help_option: Option<OptionSpec>,
    commands: Vec<RegisteredCommandSpec>,
    copied_bytes: u64,
    node_count: u64,
    parameter_count: u64,
    max_child_depth: u64,
    retained_bytes: u64,
}

pub struct ClickCommandHandle {
    pub(crate) command: Arc<dyn CommandLike>,
    metrics: GraphMetrics,
}

#[derive(Debug, Clone, Copy)]
struct GraphMetrics {
    depth: u64,
    nodes: u64,
    parameters: u64,
    retained_bytes: u64,
}

fn valid_command_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0') && !name.chars().any(char::is_whitespace)
}

fn checked_copied_bytes(
    current: u64,
    removed: usize,
    additions: &[usize],
) -> Result<u64, ClickResult> {
    let mut total = current
        .checked_sub(removed as u64)
        .ok_or(CLICK_ERROR_INVALID_STATE)?;
    for addition in additions {
        total = total
            .checked_add(*addition as u64)
            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
    }
    if total > CLICK_GRAPH_MAX_COPIED_BYTES {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    Ok(total)
}

fn checked_view_bytes(
    current: u64,
    removed: usize,
    views: &[ClickStr],
) -> Result<u64, ClickResult> {
    let mut additions = Vec::with_capacity(views.len());
    for view in views {
        if view.data.is_null() && view.len != 0 {
            return Err(CLICK_ERROR_NULL_ARGUMENT);
        }
        if view.len > crate::CLICK_MAX_BORROWED_BYTES || view.len > isize::MAX as u64 {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
        additions.push(usize::try_from(view.len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?);
    }
    checked_copied_bytes(current, removed, &additions)
}

unsafe fn new_builder<T>(value: T, output: *mut *mut T) -> ClickResult {
    // SAFETY: This forwards the public owner-slot contract.
    if let Err(error) = unsafe { crate::require_null_output(output) } {
        return error;
    }
    contain_panic(|| {
        let owner = Box::into_raw(Box::new(value));
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { output.write(owner) };
        CLICK_OK
    })
}

#[no_mangle]
/// Creates a unique mutable leaf-command builder.
///
/// # Safety
///
/// `out_builder` must be null or point to one writable null owner slot. `name`
/// must be a valid borrowed UTF-8 view for this call.
pub unsafe extern "C" fn click_command_builder_new(
    name: ClickStr,
    out_builder: *mut *mut ClickCommandBuilder,
) -> ClickResult {
    // SAFETY: Validate the output receipt before touching borrowed input.
    if let Err(error) = unsafe { crate::require_null_output(out_builder) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    let copied_bytes = match checked_view_bytes(0, 0, &[name])
        .and_then(|total| checked_copied_bytes(total, 0, &["[OPTIONS]".len()]))
    {
        Ok(total) => total,
        Err(error) => return error,
    };
    // SAFETY: The borrowed view follows the public call contract.
    let name = match unsafe { crate::copy_str(name) } {
        Ok(name) if valid_command_name(&name) => name,
        Ok(_) => return CLICK_ERROR_INVALID_ARGUMENT,
        Err(error) => return error,
    };
    // SAFETY: This forwards the public owner-slot contract.
    unsafe {
        new_builder(
            ClickCommandBuilder {
                name,
                help: None,
                epilog: None,
                short_help: None,
                options_metavar: "[OPTIONS]".to_string(),
                add_help_option: true,
                no_args_is_help: false,
                hidden: false,
                deprecated: None,
                allow_extra_args: false,
                allow_interspersed_args: true,
                ignore_unknown_options: false,
                options: Vec::new(),
                arguments: Vec::new(),
                help_option: None,
                callback: None,
                copied_bytes,
            },
            out_builder,
        )
    }
}

#[no_mangle]
/// Retains one explicit callback adapter identity on this mutable builder.
/// Replacing a prior adapter releases only the builder's prior retained Arc.
///
/// # Safety
///
/// `builder` must be live and uniquely accessed. `adapter` must be one live
/// adapter owner from this exact library.
pub unsafe extern "C" fn click_command_builder_set_callback(
    builder: *mut ClickCommandBuilder,
    adapter: *const ClickCallbackAdapterHandle,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises a live adapter owner; cloning retains its
    // exact native identity before mutating the builder.
    let adapter = match unsafe { retain_callback_adapter(adapter) } {
        Ok(adapter) => adapter,
        Err(error) => return error,
    };
    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        unsafe { (*builder).callback = Some(adapter) };
        CLICK_OK
    })
}

#[no_mangle]
/// Replaces the builder's copied help text through atomic configuration.
/// `{NULL, 0}` clears help; non-NULL zero-length UTF-8 stores `Some("")`.
///
/// # Safety
///
/// `builder` must be a live unique builder. `help` must be a valid borrowed
/// UTF-8 view for this call.
pub unsafe extern "C" fn click_command_builder_set_help(
    builder: *mut ClickCommandBuilder,
    help: ClickStr,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed-view contract.
    unsafe {
        click_command_builder_configure(
            builder,
            ClickCommandConfigInput {
                present: CLICK_COMMAND_CONFIG_HELP,
                help,
                ..ClickCommandConfigInput::default()
            },
        )
    }
}

fn neutral_str(view: ClickStr) -> bool {
    view.data.is_null() && view.len == 0
}

unsafe fn copy_optional_text_patch(
    present: u64,
    bit: u64,
    view: ClickStr,
) -> Result<Option<Option<String>>, ClickResult> {
    if present & bit == 0 {
        return Ok(None);
    }
    if view.data.is_null() && view.len == 0 {
        return Ok(Some(None));
    }
    // SAFETY: The caller promises the present text view is borrowed for this call.
    unsafe { crate::copy_str(view) }.map(|value| Some(Some(value)))
}

#[no_mangle]
/// Atomically applies every present command configuration field.
///
/// Text fields whose presence bit is clear must be `{NULL, 0}`. For optional
/// text, present `{NULL, 0}` clears to None while a present non-NULL zero-length
/// view stores meaningful `Some("")`. `options_metavar` is not optional and
/// therefore requires non-NULL data whenever present. Boolean values use the
/// corresponding bit in `flags`; a present bit with a clear flag explicitly
/// selects false. Unknown bits and nonzero reserved fields are rejected
/// without mutating the builder.
///
/// # Safety
///
/// `builder` must be live and uniquely accessed. Every present text view is
/// borrowed for this call only.
pub unsafe extern "C" fn click_command_builder_configure(
    builder: *mut ClickCommandBuilder,
    input: ClickCommandConfigInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    if input.reserved != [0; 4]
        || input.present & !CLICK_COMMAND_CONFIG_MASK != 0
        || input.flags & !CLICK_COMMAND_FLAG_MASK != 0
        || input.flags & !input.present != 0
    {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    let text_fields = [
        (CLICK_COMMAND_CONFIG_HELP, input.help),
        (CLICK_COMMAND_CONFIG_EPILOG, input.epilog),
        (CLICK_COMMAND_CONFIG_SHORT_HELP, input.short_help),
        (CLICK_COMMAND_CONFIG_OPTIONS_METAVAR, input.options_metavar),
        (CLICK_COMMAND_CONFIG_DEPRECATED, input.deprecated),
    ];
    for (bit, view) in text_fields {
        if input.present & bit == 0 && !neutral_str(view) {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
    }
    if input.present & CLICK_COMMAND_CONFIG_OPTIONS_METAVAR != 0
        && input.options_metavar.data.is_null()
    {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises a live uniquely accessed builder.
    let current = unsafe { &*builder };
    let mut removed = 0usize;
    let mut views = Vec::new();
    if input.present & CLICK_COMMAND_CONFIG_HELP != 0 {
        removed += current.help.as_ref().map_or(0, String::len);
        views.push(input.help);
    }
    if input.present & CLICK_COMMAND_CONFIG_EPILOG != 0 {
        removed += current.epilog.as_ref().map_or(0, String::len);
        views.push(input.epilog);
    }
    if input.present & CLICK_COMMAND_CONFIG_SHORT_HELP != 0 {
        removed += current.short_help.as_ref().map_or(0, String::len);
        views.push(input.short_help);
    }
    if input.present & CLICK_COMMAND_CONFIG_OPTIONS_METAVAR != 0 {
        removed += current.options_metavar.len();
        views.push(input.options_metavar);
    }
    if input.present & CLICK_COMMAND_CONFIG_DEPRECATED != 0 {
        removed += current.deprecated.as_ref().map_or(0, String::len);
        views.push(input.deprecated);
    }
    let copied_bytes = match checked_view_bytes(current.copied_bytes, removed, &views) {
        Ok(total) => total,
        Err(error) => return error,
    };

    let help = match unsafe {
        copy_optional_text_patch(input.present, CLICK_COMMAND_CONFIG_HELP, input.help)
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let epilog = match unsafe {
        copy_optional_text_patch(input.present, CLICK_COMMAND_CONFIG_EPILOG, input.epilog)
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let short_help = match unsafe {
        copy_optional_text_patch(
            input.present,
            CLICK_COMMAND_CONFIG_SHORT_HELP,
            input.short_help,
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let deprecated = match unsafe {
        copy_optional_text_patch(
            input.present,
            CLICK_COMMAND_CONFIG_DEPRECATED,
            input.deprecated,
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let options_metavar = if input.present & CLICK_COMMAND_CONFIG_OPTIONS_METAVAR != 0 {
        match unsafe { crate::copy_str(input.options_metavar) } {
            Ok(value) => Some(value),
            Err(error) => return error,
        }
    } else {
        None
    };
    let prospective = CommandConfig {
        help: help.clone().unwrap_or_else(|| current.help.clone()),
        epilog: epilog.clone().unwrap_or_else(|| current.epilog.clone()),
        short_help: short_help
            .clone()
            .unwrap_or_else(|| current.short_help.clone()),
        options_metavar: options_metavar
            .clone()
            .unwrap_or_else(|| current.options_metavar.clone()),
        add_help_option: if input.present & CLICK_COMMAND_CONFIG_ADD_HELP_OPTION != 0 {
            input.flags & CLICK_COMMAND_CONFIG_ADD_HELP_OPTION != 0
        } else {
            current.add_help_option
        },
        help_option: current.help_option.as_ref().map(OptionSpec::build),
        no_args_is_help: if input.present & CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP != 0 {
            input.flags & CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP != 0
        } else {
            current.no_args_is_help
        },
        hidden: if input.present & CLICK_COMMAND_CONFIG_HIDDEN != 0 {
            input.flags & CLICK_COMMAND_CONFIG_HIDDEN != 0
        } else {
            current.hidden
        },
        deprecated: deprecated
            .clone()
            .unwrap_or_else(|| current.deprecated.clone()),
        allow_extra_args: if input.present & CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS != 0 {
            input.flags & CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS != 0
        } else {
            current.allow_extra_args
        },
        allow_interspersed_args: if input.present & CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS
            != 0
        {
            input.flags & CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS != 0
        } else {
            current.allow_interspersed_args
        },
        ignore_unknown_options: if input.present & CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS != 0
        {
            input.flags & CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS != 0
        } else {
            current.ignore_unknown_options
        },
    };
    if prospective.validate().is_err() {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }

    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        let builder = unsafe { &mut *builder };
        builder.help = prospective.help;
        builder.epilog = prospective.epilog;
        builder.short_help = prospective.short_help;
        builder.options_metavar = prospective.options_metavar;
        builder.add_help_option = prospective.add_help_option;
        builder.no_args_is_help = prospective.no_args_is_help;
        builder.hidden = prospective.hidden;
        builder.deprecated = prospective.deprecated;
        builder.allow_extra_args = prospective.allow_extra_args;
        builder.allow_interspersed_args = prospective.allow_interspersed_args;
        builder.ignore_unknown_options = prospective.ignore_unknown_options;
        builder.copied_bytes = copied_bytes;
        CLICK_OK
    })
}

unsafe fn add_option_to_command_builder(
    builder: *mut ClickCommandBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises a live uniquely accessed builder.
    let builder_ref = unsafe { &*builder };
    if builder_ref.options.len() + builder_ref.arguments.len()
        >= CLICK_GRAPH_MAX_PARAMETERS as usize
    {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    let remaining = CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(builder_ref.copied_bytes);
    // SAFETY: The complete descriptor is borrowed for this call.
    let (option, added_bytes) = match unsafe { decode_option(input, remaining) } {
        Ok(value) => value,
        Err(error) => return error,
    };
    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        let builder = unsafe { &mut *builder };
        let destination = option.destination_name();
        if option_spellings_collide(&builder.options, &option.names)
            || builder
                .help_option
                .as_ref()
                .is_some_and(|help| option_names_overlap(&help.names, &option.names))
            || builder
                .arguments
                .iter()
                .any(|argument| argument.semantic_name() == destination)
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        builder.options.push(option);
        builder.copied_bytes += added_bytes;
        CLICK_OK
    })
}

#[no_mangle]
/// Atomically validates, copies, and adds one complete option descriptor.
///
/// # Safety
///
/// `builder` must be a live unique builder. Every descriptor view and nested
/// array is borrowed for this call only.
pub unsafe extern "C" fn click_command_builder_add_option(
    builder: *mut ClickCommandBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed descriptor contract.
    contain_panic(|| unsafe { add_option_to_command_builder(builder, input) })
}

unsafe fn add_argument_to_command_builder(
    builder: *mut ClickCommandBuilder,
    input: ClickArgumentInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises a live uniquely accessed builder.
    let builder_ref = unsafe { &*builder };
    if builder_ref.options.len() + builder_ref.arguments.len()
        >= CLICK_GRAPH_MAX_PARAMETERS as usize
    {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    let remaining = CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(builder_ref.copied_bytes);
    // SAFETY: The complete descriptor is borrowed for this call.
    let (argument, added_bytes) = match unsafe { decode_argument(input, remaining) } {
        Ok(value) => value,
        Err(error) => return error,
    };
    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        let builder = unsafe { &mut *builder };
        if builder
            .arguments
            .iter()
            .any(|existing| existing.semantic_name() == argument.semantic_name())
            || builder
                .options
                .iter()
                .any(|option| option.destination_name() == argument.semantic_name())
            || builder
                .help_option
                .as_ref()
                .is_some_and(|option| option.destination_name() == argument.semantic_name())
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        builder.arguments.push(argument);
        builder.copied_bytes += added_bytes;
        CLICK_OK
    })
}

#[no_mangle]
/// Atomically validates, copies, and adds one complete argument descriptor.
///
/// # Safety
///
/// `builder` must be a live unique builder. Every descriptor view and nested
/// array is borrowed for this call only.
pub unsafe extern "C" fn click_command_builder_add_argument(
    builder: *mut ClickCommandBuilder,
    input: ClickArgumentInput,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed descriptor contract.
    contain_panic(|| unsafe { add_argument_to_command_builder(builder, input) })
}

fn option_names_overlap(left: &[String], right: &[String]) -> bool {
    left.iter().any(|name| right.contains(name))
}

fn option_spellings_collide(existing: &[OptionSpec], names: &[String]) -> bool {
    existing
        .iter()
        .any(|option| option_names_overlap(&option.names, names))
}

#[no_mangle]
/// Atomically replaces the command's explicit help option. The descriptor must
/// be an eager, optional constant flag whose value is exactly `"true"`.
/// Successful replacement implicitly enables `add_help_option`.
///
/// # Safety
///
/// `builder` must be a live unique builder; all descriptor storage is borrowed
/// for this call only.
pub unsafe extern "C" fn click_command_builder_set_help_option(
    builder: *mut ClickCommandBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    contain_panic(|| {
        if crate::callback_entry_is_reentrant() {
            return crate::CLICK_ERROR_CALLBACK;
        }
        if builder.is_null() {
            return CLICK_ERROR_NULL_ARGUMENT;
        }
        // SAFETY: Caller promises one live unique builder.
        let current = unsafe { &*builder };
        let removed = current
            .help_option
            .as_ref()
            .map_or(0, |value| value.copied_bytes);
        let base = match current.copied_bytes.checked_sub(removed) {
            Some(value) => value,
            None => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The complete descriptor is borrowed for this call.
        let (option, added) = match unsafe {
            decode_option(input, CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(base))
        } {
            Ok(value) if value.0.is_help_option_compatible() => value,
            Ok(_) => return CLICK_ERROR_INVALID_ARGUMENT,
            Err(error) => return error,
        };
        if option_spellings_collide(&current.options, &option.names) {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        let destination = option.destination_name();
        if current
            .arguments
            .iter()
            .any(|argument| argument.semantic_name() == destination)
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        contain_panic(|| {
            // SAFETY: Caller promises one live unique builder.
            let builder = unsafe { &mut *builder };
            builder.help_option = Some(option);
            builder.add_help_option = true;
            builder.copied_bytes = base + added;
            CLICK_OK
        })
    })
}

fn build_command(spec: &ClickCommandBuilder) -> Command {
    let mut builder = Command::new(&spec.name)
        .options_metavar(&spec.options_metavar)
        .add_help_option(spec.add_help_option)
        .no_args_is_help(spec.no_args_is_help)
        .allow_extra_args(spec.allow_extra_args)
        .allow_interspersed_args(spec.allow_interspersed_args)
        .ignore_unknown_options(spec.ignore_unknown_options);
    if let Some(help) = &spec.help {
        builder = builder.help(help);
    }
    if let Some(epilog) = &spec.epilog {
        builder = builder.epilog(epilog);
    }
    if let Some(short_help) = &spec.short_help {
        builder = builder.short_help(short_help);
    }
    if spec.hidden {
        builder = builder.hidden();
    }
    if let Some(deprecated) = &spec.deprecated {
        builder = builder.deprecated(deprecated);
    }
    if let Some(help_option) = &spec.help_option {
        builder = builder.help_option(help_option.build());
    }
    for option in &spec.options {
        builder = builder.option(option.build());
    }
    for argument in &spec.arguments {
        builder = builder.argument(argument.build());
    }
    if let Some(adapter) = &spec.callback {
        let adapter = Arc::clone(adapter);
        builder = builder.callback(move |context| adapter.invoke(context));
    }
    builder.build()
}

#[no_mangle]
/// Consumes a command builder on success and publishes an immutable owner.
///
/// # Safety
///
/// `builder` must point to one live builder owner slot. `out_command` must
/// point to a null owner slot and must not alias `builder`.
pub unsafe extern "C" fn click_command_builder_finish(
    builder: *mut *mut ClickCommandBuilder,
    out_command: *mut *mut ClickCommandHandle,
) -> ClickResult {
    if builder.is_null() || out_command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    if builder.cast::<u8>() == out_command.cast::<u8>() {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    // SAFETY: Validate the owner output before any callback-scope or handle access.
    if let Err(error) = unsafe { crate::require_null_output(out_command) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    // SAFETY: The caller promises readable owner slots.
    if unsafe { (*builder).is_null() } {
        return CLICK_ERROR_INVALID_STATE;
    }
    contain_panic(|| {
        // SAFETY: The caller promises the slot contains one live builder.
        let command = build_command(unsafe { &**builder });
        // SAFETY: The caller promises the slot contains one live builder.
        let builder_ref = unsafe { &**builder };
        let output = Box::into_raw(Box::new(ClickCommandHandle {
            command: Arc::new(command),
            metrics: GraphMetrics {
                depth: 1,
                nodes: 1,
                parameters: (builder_ref.options.len() + builder_ref.arguments.len()) as u64,
                retained_bytes: builder_ref.copied_bytes,
            },
        }));
        // SAFETY: All fallible work is complete; consume and null the builder.
        let consumed = unsafe { builder.replace(ptr::null_mut()) };
        unsafe { drop(Box::from_raw(consumed)) };
        // SAFETY: The caller supplied the validated null output slot.
        unsafe { out_command.write(output) };
        CLICK_OK
    })
}

#[no_mangle]
/// Creates a unique mutable group builder.
///
/// # Safety
///
/// Same owner-slot and borrowed-name contract as `click_command_builder_new`.
pub unsafe extern "C" fn click_group_builder_new(
    name: ClickStr,
    out_builder: *mut *mut ClickGroupBuilder,
) -> ClickResult {
    // SAFETY: Validate the output receipt before touching borrowed input.
    if let Err(error) = unsafe { crate::require_null_output(out_builder) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    let copied_bytes = match checked_view_bytes(0, 0, &[name]) {
        Ok(total) => total,
        Err(error) => return error,
    };
    // SAFETY: The borrowed view follows the public call contract.
    let name = match unsafe { crate::copy_str(name) } {
        Ok(name) if valid_command_name(&name) => name,
        Ok(_) => return CLICK_ERROR_INVALID_ARGUMENT,
        Err(error) => return error,
    };
    // SAFETY: This forwards the public owner-slot contract.
    unsafe {
        new_builder(
            ClickGroupBuilder {
                name,
                help: None,
                epilog: None,
                short_help: None,
                hidden: false,
                deprecated: None,
                add_help_option: true,
                no_args_is_help: None,
                chain: false,
                invoke_without_command: false,
                subcommand_required: None,
                subcommand_metavar: None,
                options: Vec::new(),
                arguments: Vec::new(),
                help_option: None,
                commands: Vec::new(),
                copied_bytes,
                node_count: 1,
                parameter_count: 0,
                max_child_depth: 0,
                retained_bytes: copied_bytes,
            },
            out_builder,
        )
    }
}

#[no_mangle]
/// Replaces the group builder's copied help text through atomic configuration.
/// `{NULL, 0}` clears help; non-NULL zero-length UTF-8 stores `Some("")`.
///
/// # Safety
///
/// `builder` must be live and unique; `help` is borrowed for this call.
pub unsafe extern "C" fn click_group_builder_set_help(
    builder: *mut ClickGroupBuilder,
    help: ClickStr,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed-view contract.
    unsafe {
        click_group_builder_configure(
            builder,
            ClickGroupConfigInput {
                present: CLICK_GROUP_CONFIG_HELP,
                help,
                ..ClickGroupConfigInput::default()
            },
        )
    }
}

#[no_mangle]
/// Atomically applies every present group configuration field.
///
/// Text presence, boolean flags, reserved fields, and transactional failure
/// semantics match `click_command_builder_configure`.
///
/// # Safety
///
/// `builder` must be live and uniquely accessed. Present text views are
/// borrowed for this call only.
pub unsafe extern "C" fn click_group_builder_configure(
    builder: *mut ClickGroupBuilder,
    input: ClickGroupConfigInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    if input.reserved != [0; 4]
        || input.present & !CLICK_GROUP_CONFIG_MASK != 0
        || input.flags & !CLICK_GROUP_FLAG_MASK != 0
        || input.flags & !input.present != 0
    {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    let text_fields = [
        (CLICK_GROUP_CONFIG_HELP, input.help),
        (CLICK_GROUP_CONFIG_EPILOG, input.epilog),
        (CLICK_GROUP_CONFIG_SHORT_HELP, input.short_help),
        (CLICK_GROUP_CONFIG_DEPRECATED, input.deprecated),
        (
            CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR,
            input.subcommand_metavar,
        ),
    ];
    for (bit, view) in text_fields {
        if input.present & bit == 0 && !neutral_str(view) {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
    }
    // SAFETY: The caller promises a live uniquely accessed builder.
    let current = unsafe { &*builder };
    let mut removed = 0usize;
    let mut views = Vec::new();
    if input.present & CLICK_GROUP_CONFIG_HELP != 0 {
        removed += current.help.as_ref().map_or(0, String::len);
        views.push(input.help);
    }
    if input.present & CLICK_GROUP_CONFIG_EPILOG != 0 {
        removed += current.epilog.as_ref().map_or(0, String::len);
        views.push(input.epilog);
    }
    if input.present & CLICK_GROUP_CONFIG_SHORT_HELP != 0 {
        removed += current.short_help.as_ref().map_or(0, String::len);
        views.push(input.short_help);
    }
    if input.present & CLICK_GROUP_CONFIG_DEPRECATED != 0 {
        removed += current.deprecated.as_ref().map_or(0, String::len);
        views.push(input.deprecated);
    }
    if input.present & CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR != 0 {
        removed += current.subcommand_metavar.as_ref().map_or(0, String::len);
        views.push(input.subcommand_metavar);
    }
    let copied_bytes = match checked_view_bytes(current.copied_bytes, removed, &views) {
        Ok(total) => total,
        Err(error) => return error,
    };
    let child_bytes = current.retained_bytes.saturating_sub(current.copied_bytes);
    let retained_bytes = match child_bytes.checked_add(copied_bytes) {
        Some(total) if total <= CLICK_GRAPH_MAX_RETAINED_BYTES => total,
        _ => return CLICK_ERROR_LIMIT_EXCEEDED,
    };

    let help = match unsafe {
        copy_optional_text_patch(input.present, CLICK_GROUP_CONFIG_HELP, input.help)
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let epilog = match unsafe {
        copy_optional_text_patch(input.present, CLICK_GROUP_CONFIG_EPILOG, input.epilog)
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let short_help = match unsafe {
        copy_optional_text_patch(
            input.present,
            CLICK_GROUP_CONFIG_SHORT_HELP,
            input.short_help,
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let deprecated = match unsafe {
        copy_optional_text_patch(
            input.present,
            CLICK_GROUP_CONFIG_DEPRECATED,
            input.deprecated,
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let subcommand_metavar = match unsafe {
        copy_optional_text_patch(
            input.present,
            CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR,
            input.subcommand_metavar,
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let prospective = GroupConfig {
        help: help.clone().unwrap_or_else(|| current.help.clone()),
        epilog: epilog.clone().unwrap_or_else(|| current.epilog.clone()),
        short_help: short_help
            .clone()
            .unwrap_or_else(|| current.short_help.clone()),
        hidden: if input.present & CLICK_GROUP_CONFIG_HIDDEN != 0 {
            input.flags & CLICK_GROUP_CONFIG_HIDDEN != 0
        } else {
            current.hidden
        },
        deprecated: deprecated
            .clone()
            .unwrap_or_else(|| current.deprecated.clone()),
        add_help_option: if input.present & CLICK_GROUP_CONFIG_ADD_HELP_OPTION != 0 {
            input.flags & CLICK_GROUP_CONFIG_ADD_HELP_OPTION != 0
        } else {
            current.add_help_option
        },
        help_option: current.help_option.as_ref().map(OptionSpec::build),
        no_args_is_help: if input.present & CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP != 0 {
            Some(input.flags & CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP != 0)
        } else {
            current.no_args_is_help
        },
        chain: if input.present & CLICK_GROUP_CONFIG_CHAIN != 0 {
            input.flags & CLICK_GROUP_CONFIG_CHAIN != 0
        } else {
            current.chain
        },
        invoke_without_command: if input.present & CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND != 0 {
            input.flags & CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND != 0
        } else {
            current.invoke_without_command
        },
        subcommand_required: if input.present & CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED != 0 {
            Some(input.flags & CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED != 0)
        } else {
            current.subcommand_required
        },
        subcommand_metavar: subcommand_metavar
            .clone()
            .unwrap_or_else(|| current.subcommand_metavar.clone()),
    };
    if prospective.validate().is_err() {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }

    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        let builder = unsafe { &mut *builder };
        builder.help = prospective.help;
        builder.epilog = prospective.epilog;
        builder.short_help = prospective.short_help;
        builder.hidden = prospective.hidden;
        builder.deprecated = prospective.deprecated;
        builder.add_help_option = prospective.add_help_option;
        builder.no_args_is_help = prospective.no_args_is_help;
        builder.chain = prospective.chain;
        builder.invoke_without_command = prospective.invoke_without_command;
        builder.subcommand_required = prospective.subcommand_required;
        builder.subcommand_metavar = prospective.subcommand_metavar;
        builder.copied_bytes = copied_bytes;
        builder.retained_bytes = retained_bytes;
        CLICK_OK
    })
}

unsafe fn add_option_to_group_builder(
    builder: *mut ClickGroupBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: Caller promises a live unique builder.
    let current = unsafe { &*builder };
    if current.options.len() + current.arguments.len() >= CLICK_GRAPH_MAX_PARAMETERS as usize
        || current.parameter_count >= CLICK_GRAPH_MAX_TOTAL_PARAMETERS
    {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    // SAFETY: The complete descriptor is borrowed for this call.
    let (option, added) = match unsafe {
        decode_option(
            input,
            CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(current.copied_bytes),
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let retained_bytes = match current.retained_bytes.checked_add(added) {
        Some(value) if value <= CLICK_GRAPH_MAX_RETAINED_BYTES => value,
        _ => return CLICK_ERROR_LIMIT_EXCEEDED,
    };
    contain_panic(|| {
        // SAFETY: Caller promises a live unique builder.
        let builder = unsafe { &mut *builder };
        let destination = option.destination_name();
        if option_spellings_collide(&builder.options, &option.names)
            || builder
                .help_option
                .as_ref()
                .is_some_and(|help| option_names_overlap(&help.names, &option.names))
            || builder
                .arguments
                .iter()
                .any(|argument| argument.semantic_name() == destination)
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        builder.options.push(option);
        builder.copied_bytes += added;
        builder.retained_bytes = retained_bytes;
        builder.parameter_count += 1;
        CLICK_OK
    })
}

#[no_mangle]
/// Atomically validates, copies, and adds one complete option descriptor to a
/// group/collection command.
///
/// # Safety
///
/// `builder` must be live and unique; the descriptor tree is borrowed for this
/// call only.
pub unsafe extern "C" fn click_group_builder_add_option(
    builder: *mut ClickGroupBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed descriptor contract.
    contain_panic(|| unsafe { add_option_to_group_builder(builder, input) })
}

unsafe fn add_argument_to_group_builder(
    builder: *mut ClickGroupBuilder,
    input: ClickArgumentInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: Caller promises a live unique builder.
    let current = unsafe { &*builder };
    if current.options.len() + current.arguments.len() >= CLICK_GRAPH_MAX_PARAMETERS as usize
        || current.parameter_count >= CLICK_GRAPH_MAX_TOTAL_PARAMETERS
    {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    // SAFETY: The complete descriptor is borrowed for this call.
    let (argument, added) = match unsafe {
        decode_argument(
            input,
            CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(current.copied_bytes),
        )
    } {
        Ok(value) => value,
        Err(error) => return error,
    };
    let retained_bytes = match current.retained_bytes.checked_add(added) {
        Some(value) if value <= CLICK_GRAPH_MAX_RETAINED_BYTES => value,
        _ => return CLICK_ERROR_LIMIT_EXCEEDED,
    };
    contain_panic(|| {
        // SAFETY: Caller promises a live unique builder.
        let builder = unsafe { &mut *builder };
        if builder
            .arguments
            .iter()
            .any(|existing| existing.semantic_name() == argument.semantic_name())
            || builder
                .options
                .iter()
                .any(|option| option.destination_name() == argument.semantic_name())
            || builder
                .help_option
                .as_ref()
                .is_some_and(|option| option.destination_name() == argument.semantic_name())
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        builder.arguments.push(argument);
        builder.copied_bytes += added;
        builder.retained_bytes = retained_bytes;
        builder.parameter_count += 1;
        CLICK_OK
    })
}

#[no_mangle]
/// Atomically validates, copies, and adds one complete argument descriptor to
/// a group/collection command.
///
/// # Safety
///
/// `builder` must be live and unique; the descriptor tree is borrowed for this
/// call only.
pub unsafe extern "C" fn click_group_builder_add_argument(
    builder: *mut ClickGroupBuilder,
    input: ClickArgumentInput,
) -> ClickResult {
    // SAFETY: This forwards the same live-builder and borrowed descriptor contract.
    contain_panic(|| unsafe { add_argument_to_group_builder(builder, input) })
}

#[no_mangle]
/// Atomically replaces the group's explicit help option and enables it. The
/// same strict help-option shape as the command operation is required.
///
/// # Safety
///
/// `builder` must be live and unique; the descriptor tree is borrowed for this
/// call only.
pub unsafe extern "C" fn click_group_builder_set_help_option(
    builder: *mut ClickGroupBuilder,
    input: ClickOptionInput,
) -> ClickResult {
    contain_panic(|| {
        if crate::callback_entry_is_reentrant() {
            return crate::CLICK_ERROR_CALLBACK;
        }
        if builder.is_null() {
            return CLICK_ERROR_NULL_ARGUMENT;
        }
        // SAFETY: Caller promises a live unique builder.
        let current = unsafe { &*builder };
        let removed = current
            .help_option
            .as_ref()
            .map_or(0, |value| value.copied_bytes);
        let base_copied = match current.copied_bytes.checked_sub(removed) {
            Some(value) => value,
            None => return CLICK_ERROR_INVALID_STATE,
        };
        let base_retained = match current.retained_bytes.checked_sub(removed) {
            Some(value) => value,
            None => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The complete descriptor is borrowed for this call.
        let (option, added) = match unsafe {
            decode_option(
                input,
                CLICK_GRAPH_MAX_COPIED_BYTES.saturating_sub(base_copied),
            )
        } {
            Ok(value) if value.0.is_help_option_compatible() => value,
            Ok(_) => return CLICK_ERROR_INVALID_ARGUMENT,
            Err(error) => return error,
        };
        if option_spellings_collide(&current.options, &option.names) {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        let destination = option.destination_name();
        if current
            .arguments
            .iter()
            .any(|argument| argument.semantic_name() == destination)
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        let retained_bytes = match base_retained.checked_add(added) {
            Some(value) if value <= CLICK_GRAPH_MAX_RETAINED_BYTES => value,
            _ => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        contain_panic(|| {
            // SAFETY: Caller promises a live unique builder.
            let builder = unsafe { &mut *builder };
            builder.help_option = Some(option);
            builder.add_help_option = true;
            builder.copied_bytes = base_copied + added;
            builder.retained_bytes = retained_bytes;
            CLICK_OK
        })
    })
}

#[no_mangle]
/// Retains an immutable child command in a group builder.
///
/// # Safety
///
/// Both pointers must be live owners from this exact library. The caller
/// retains and may destroy its original `command` handle after this succeeds.
pub unsafe extern "C" fn click_group_builder_add_command(
    builder: *mut ClickGroupBuilder,
    command: *const ClickCommandHandle,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() || command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: Both handles were checked and are live by contract.
    let name = match unsafe { (*command).command.name() } {
        Some(name) => name.to_string(),
        None => return CLICK_ERROR_INVALID_ARGUMENT,
    };
    add_registered_command(builder, command, vec![name])
}

fn add_registered_command(
    builder: *mut ClickGroupBuilder,
    command: *const ClickCommandHandle,
    names: Vec<String>,
) -> ClickResult {
    // SAFETY: Public callers validate both live handles before entering.
    let builder_ref = unsafe { &*builder };
    // SAFETY: Public callers validate both live handles before entering.
    let command_ref = unsafe { &*command };
    if names.is_empty() || names.iter().any(|name| !valid_command_name(name)) {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    if builder_ref.commands.len().saturating_add(names.len()) > CLICK_GRAPH_MAX_CHILDREN as usize {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    let mut unique_names = std::collections::HashSet::with_capacity(names.len());
    if names.iter().any(|name| !unique_names.insert(name.as_str()))
        || names.iter().any(|name| {
            builder_ref
                .commands
                .iter()
                .any(|existing| existing.name == *name)
        })
    {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    let already_retained = builder_ref
        .commands
        .iter()
        .any(|existing| Arc::ptr_eq(&existing.command, &command_ref.command));
    let added_name_bytes = names.iter().map(String::len).sum::<usize>();
    let copied_bytes = match checked_copied_bytes(builder_ref.copied_bytes, 0, &[added_name_bytes])
    {
        Ok(total) => total,
        Err(error) => return error,
    };
    let (node_count, parameter_count, max_child_depth, child_retained_bytes) = if already_retained {
        (
            builder_ref.node_count,
            builder_ref.parameter_count,
            builder_ref.max_child_depth,
            0,
        )
    } else {
        let node_count = match builder_ref
            .node_count
            .checked_add(command_ref.metrics.nodes)
        {
            Some(total) if total <= CLICK_GRAPH_MAX_NODES => total,
            _ => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        let parameter_count = match builder_ref
            .parameter_count
            .checked_add(command_ref.metrics.parameters)
        {
            Some(total) if total <= CLICK_GRAPH_MAX_TOTAL_PARAMETERS => total,
            _ => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        let max_child_depth = builder_ref.max_child_depth.max(command_ref.metrics.depth);
        match max_child_depth.checked_add(1) {
            Some(depth) if depth <= CLICK_GRAPH_MAX_DEPTH => {}
            _ => return CLICK_ERROR_LIMIT_EXCEEDED,
        }
        (
            node_count,
            parameter_count,
            max_child_depth,
            command_ref.metrics.retained_bytes,
        )
    };
    let retained_bytes = match builder_ref
        .retained_bytes
        .checked_add(added_name_bytes as u64)
        .and_then(|total| total.checked_add(child_retained_bytes))
    {
        Some(total) if total <= CLICK_GRAPH_MAX_RETAINED_BYTES => total,
        _ => return CLICK_ERROR_LIMIT_EXCEEDED,
    };
    contain_panic(|| {
        // SAFETY: The caller promises a live uniquely accessed builder.
        let builder = unsafe { &mut *builder };
        if builder.commands.try_reserve(names.len()).is_err() {
            return CLICK_ERROR_LIMIT_EXCEEDED;
        }
        for name in names {
            builder.commands.push(RegisteredCommandSpec {
                name,
                command: Arc::clone(&command_ref.command),
            });
        }
        builder.copied_bytes = copied_bytes;
        builder.node_count = node_count;
        builder.parameter_count = parameter_count;
        builder.max_child_depth = max_child_depth;
        builder.retained_bytes = retained_bytes;
        CLICK_OK
    })
}

#[no_mangle]
/// Atomically retains one child under an explicit registration name and zero
/// or more aliases. One command identity is counted once even when registered
/// under multiple names; each registration name remains independently owned.
///
/// # Safety
///
/// `builder` and `command` must be live. `name`, the aliases array, and every
/// alias view are borrowed for this call. `aliases` may be NULL only when
/// `aliases_len` is zero.
pub unsafe extern "C" fn click_group_builder_add_command_registration(
    builder: *mut ClickGroupBuilder,
    command: *const ClickCommandHandle,
    input: ClickCommandRegistrationInput,
) -> ClickResult {
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if builder.is_null() || command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    if input.reserved != [0; 4] {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    if input.aliases_len > CLICK_GRAPH_MAX_CHILDREN || input.aliases_len > isize::MAX as u64 {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    if input.aliases.is_null() && input.aliases_len != 0 {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    let alias_count = match usize::try_from(input.aliases_len) {
        Ok(value) => value,
        Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
    };
    // SAFETY: The caller promises a readable aliases array for this call.
    let aliases = if alias_count == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(input.aliases, alias_count) }
    };
    let mut views = Vec::with_capacity(alias_count + 1);
    views.push(input.name);
    views.extend_from_slice(aliases);
    // SAFETY: The caller promises a live uniquely accessed builder.
    let current = unsafe { &*builder };
    if let Err(error) = checked_view_bytes(current.copied_bytes, 0, &views) {
        return error;
    }
    let mut names = Vec::with_capacity(views.len());
    for view in views {
        // SAFETY: Descriptor strings are borrowed for this call.
        match unsafe { crate::copy_str(view) } {
            Ok(name) => names.push(name),
            Err(error) => return error,
        }
    }
    add_registered_command(builder, command, names)
}

fn build_group(spec: &ClickGroupBuilder) -> Group {
    let mut builder = Group::new(&spec.name);
    if let Some(help) = &spec.help {
        builder = builder.help(help);
    }
    if let Some(epilog) = &spec.epilog {
        builder = builder.epilog(epilog);
    }
    if let Some(short_help) = &spec.short_help {
        builder = builder.short_help(short_help);
    }
    if spec.hidden {
        builder = builder.hidden();
    }
    if let Some(deprecated) = &spec.deprecated {
        builder = builder.deprecated(deprecated);
    }
    builder = builder
        .add_help_option(spec.add_help_option)
        .chain(spec.chain)
        .invoke_without_command(spec.invoke_without_command);
    if let Some(help_option) = &spec.help_option {
        builder = builder.help_option(help_option.build());
    }
    if let Some(value) = spec.no_args_is_help {
        builder = builder.no_args_is_help(value);
    }
    if let Some(value) = spec.subcommand_required {
        builder = builder.subcommand_required(value);
    }
    if let Some(metavar) = &spec.subcommand_metavar {
        builder = builder.subcommand_metavar(metavar);
    }
    for option in &spec.options {
        builder = builder.option(option.build());
    }
    for argument in &spec.arguments {
        builder = builder.argument(argument.build());
    }
    for registration in &spec.commands {
        builder =
            builder.command_shared_with_name(&registration.name, Arc::clone(&registration.command));
    }
    builder.build()
}

#[no_mangle]
/// Consumes a group builder on success and publishes an immutable graph owner.
///
/// # Safety
///
/// Same consuming owner-slot contract as `click_command_builder_finish`.
pub unsafe extern "C" fn click_group_builder_finish(
    builder: *mut *mut ClickGroupBuilder,
    out_command: *mut *mut ClickCommandHandle,
) -> ClickResult {
    if builder.is_null() || out_command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    if builder.cast::<u8>() == out_command.cast::<u8>() {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    // SAFETY: Validate the owner output before any callback-scope or handle access.
    if let Err(error) = unsafe { crate::require_null_output(out_command) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    // SAFETY: The caller promises readable owner slots.
    if unsafe { (*builder).is_null() } {
        return CLICK_ERROR_INVALID_STATE;
    }
    contain_panic(|| {
        // SAFETY: The caller promises the slot contains one live builder.
        let group = build_group(unsafe { &**builder });
        // SAFETY: The caller promises the slot contains one live builder.
        let builder_ref = unsafe { &**builder };
        let output = Box::into_raw(Box::new(ClickCommandHandle {
            command: Arc::new(group),
            metrics: GraphMetrics {
                depth: builder_ref.max_child_depth + 1,
                nodes: builder_ref.node_count,
                parameters: builder_ref.parameter_count,
                retained_bytes: builder_ref.retained_bytes,
            },
        }));
        // SAFETY: All fallible work is complete; consume and null the builder.
        let consumed = unsafe { builder.replace(ptr::null_mut()) };
        unsafe { drop(Box::from_raw(consumed)) };
        // SAFETY: The caller supplied the validated null output slot.
        unsafe { out_command.write(output) };
        CLICK_OK
    })
}

#[no_mangle]
/// Returns the deterministic nonzero root node ID for this graph.
///
/// # Safety
///
/// `command` must be live; `out_id` must be writable when non-null.
pub unsafe extern "C" fn click_command_root_id(
    command: *const ClickCommandHandle,
    out_id: *mut u64,
) -> ClickResult {
    if out_id.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplies writable output storage.
    unsafe { out_id.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live command handle.
        let index = index_command_graph(unsafe { (*command).command.as_ref() });
        // SAFETY: The caller supplies writable output storage.
        unsafe { out_id.write(index.root_id().get()) };
        CLICK_OK
    })
}

#[no_mangle]
/// Copies the bounded canonical command snapshot into a Click-owned buffer.
///
/// # Safety
///
/// `command` must be live; `out_snapshot` must point to a neutral buffer.
pub unsafe extern "C" fn click_command_snapshot(
    command: *const ClickCommandHandle,
    out_snapshot: *mut ClickBuffer,
) -> ClickResult {
    if out_snapshot.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises readable, writable output storage.
    if unsafe { !(*out_snapshot).data.is_null() || (*out_snapshot).len != 0 } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live command handle.
        let artifact = match SnapshotArtifact::from_command(
            unsafe { (*command).command.as_ref() },
            SnapshotLimits::default(),
        ) {
            Ok(artifact) => artifact,
            Err(error) if error.code() == SnapshotErrorCode::LimitExceeded => {
                return CLICK_ERROR_LIMIT_EXCEEDED;
            }
            Err(_) => return CLICK_ERROR_SNAPSHOT,
        };
        // SAFETY: The caller supplied a neutral writable owner.
        unsafe {
            out_snapshot.write(ClickBuffer::from_vec(artifact.as_bytes().to_vec()));
        }
        CLICK_OK
    })
}

unsafe fn destroy_owner<T>(owner: *mut *mut T) {
    if owner.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises one writable family owner slot.
        let value = unsafe { owner.replace(ptr::null_mut()) };
        if !value.is_null() {
            // SAFETY: This is the unique owner returned by this family.
            unsafe { drop(Box::from_raw(value)) };
        }
    }));
}

#[no_mangle]
/// Consumes and nulls one command-builder owner slot. NULL is accepted.
///
/// # Safety
///
/// The argument must be null or a writable owner slot containing null or one
/// live command builder from this library.
pub unsafe extern "C" fn click_command_builder_destroy(owner: *mut *mut ClickCommandBuilder) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    // SAFETY: This forwards the public family owner-slot contract.
    unsafe { destroy_owner(owner) };
}

#[no_mangle]
/// Consumes and nulls one group-builder owner slot. NULL is accepted.
///
/// # Safety
///
/// The argument must be null or a writable owner slot containing null or one
/// live group builder from this library.
pub unsafe extern "C" fn click_group_builder_destroy(owner: *mut *mut ClickGroupBuilder) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    // SAFETY: This forwards the public family owner-slot contract.
    unsafe { destroy_owner(owner) };
}

#[no_mangle]
/// Consumes and nulls one immutable command-graph owner slot. NULL is accepted.
///
/// # Safety
///
/// The argument must be null or a writable owner slot containing null or one
/// live command graph from this library.
pub unsafe extern "C" fn click_command_destroy(owner: *mut *mut ClickCommandHandle) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    // SAFETY: This forwards the public family owner-slot contract.
    unsafe { destroy_owner(owner) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClickOptionalStr, ClickParameterTypeInput, CLICK_OPTION_ACTION_BOOL_FLAG,
        CLICK_PARAMETER_TYPE_BOOL,
    };

    fn view(value: &str) -> ClickStr {
        ClickStr {
            data: value.as_ptr(),
            len: value.len() as u64,
        }
    }

    fn bool_option(names: &[ClickStr], help: Option<&str>, required: u8) -> ClickOptionInput {
        ClickOptionInput {
            names: names.as_ptr(),
            names_len: names.len() as u64,
            help: help.map_or_else(ClickOptionalStr::default, |value| ClickOptionalStr {
                present: 1,
                value: view(value),
                ..ClickOptionalStr::default()
            }),
            type_: ClickParameterTypeInput {
                tag: CLICK_PARAMETER_TYPE_BOOL,
                ..ClickParameterTypeInput::default()
            },
            action: CLICK_OPTION_ACTION_BOOL_FLAG,
            required,
            ..ClickOptionInput::default()
        }
    }

    fn string_argument(name: &str, help: Option<&str>, required: u8) -> ClickArgumentInput {
        ClickArgumentInput {
            name: view(name),
            help: help.map_or_else(ClickOptionalStr::default, |value| ClickOptionalStr {
                present: 1,
                value: view(value),
                ..ClickOptionalStr::default()
            }),
            required,
            ..ClickArgumentInput::default()
        }
    }

    #[test]
    fn finished_group_retains_child_and_snapshots_stable_ids() {
        let mut leaf = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("greet"), &mut leaf) },
            CLICK_OK
        );
        let option_names = [view("--shout")];
        let option = bool_option(&option_names, Some("Uppercase"), 0);
        assert_eq!(
            unsafe { click_command_builder_add_option(leaf, option) },
            CLICK_OK
        );
        let argument = string_argument("name", Some("Name"), 1);
        assert_eq!(
            unsafe { click_command_builder_add_argument(leaf, argument) },
            CLICK_OK
        );
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut leaf, &mut command) },
            CLICK_OK
        );
        assert!(leaf.is_null());

        let mut group = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("root"), &mut group) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_group_builder_add_command(group, command) },
            CLICK_OK
        );
        unsafe { click_command_destroy(&mut command) };
        let mut root = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_finish(&mut group, &mut root) },
            CLICK_OK
        );

        let mut root_id = 0;
        assert_eq!(
            unsafe { click_command_root_id(root, &mut root_id) },
            CLICK_OK
        );
        assert_eq!(root_id, 1);
        let mut snapshot = ClickBuffer::default();
        assert_eq!(
            unsafe { click_command_snapshot(root, &mut snapshot) },
            CLICK_OK
        );
        assert!(!snapshot.data.is_null());
        assert!(snapshot.len > 40);
        let first_bytes =
            unsafe { std::slice::from_raw_parts(snapshot.data, snapshot.len as usize).to_vec() };
        unsafe { crate::click_buffer_free(&mut snapshot) };

        let mut second = ClickBuffer::default();
        assert_eq!(
            unsafe { click_command_snapshot(root, &mut second) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(second.data, second.len as usize) },
            first_bytes
        );
        unsafe { crate::click_buffer_free(&mut second) };

        let address = root as usize;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let first_bytes = &first_bytes;
                scope.spawn(move || {
                    let root = address as *const ClickCommandHandle;
                    let mut id = 0;
                    assert_eq!(unsafe { click_command_root_id(root, &mut id) }, CLICK_OK);
                    assert_eq!(id, 1);
                    let mut bytes = ClickBuffer::default();
                    assert_eq!(
                        unsafe { click_command_snapshot(root, &mut bytes) },
                        CLICK_OK
                    );
                    assert_eq!(
                        unsafe { std::slice::from_raw_parts(bytes.data, bytes.len as usize) },
                        first_bytes
                    );
                    unsafe { crate::click_buffer_free(&mut bytes) };
                });
            }
        });
        unsafe { click_command_destroy(&mut root) };
    }

    #[test]
    fn constructors_and_finishes_preserve_owner_receipts_on_failure() {
        let invalid = ClickStr {
            data: ptr::dangling(),
            len: 1,
        };
        assert_eq!(
            unsafe { click_command_builder_new(invalid, ptr::null_mut()) },
            CLICK_ERROR_NULL_ARGUMENT
        );

        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("leaf"), &mut builder) },
            CLICK_OK
        );
        let original = builder;
        assert_eq!(
            unsafe { click_command_builder_new(invalid, &mut builder) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(builder, original);

        let slot = ptr::addr_of_mut!(builder);
        assert_eq!(
            unsafe { click_command_builder_finish(slot, slot.cast()) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(builder, original);
        unsafe { click_command_builder_destroy(&mut builder) };
    }

    #[test]
    fn malformed_duplicate_and_limit_inputs_leave_builder_usable() {
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("leaf"), &mut builder) },
            CLICK_OK
        );
        for invalid in ["--", "---x", "-ab"] {
            let names = [view(invalid)];
            let option = bool_option(&names, None, 0);
            assert_eq!(
                unsafe { click_command_builder_add_option(builder, option) },
                CLICK_ERROR_INVALID_ARGUMENT
            );
        }
        let valid_names = [view("--valid")];
        let valid = bool_option(&valid_names, None, 0);
        assert_eq!(
            unsafe { click_command_builder_add_option(builder, valid) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_add_option(builder, valid) },
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let oversized_view = ClickStr {
            data: ptr::dangling(),
            len: CLICK_GRAPH_MAX_COPIED_BYTES + 1,
        };
        assert_eq!(
            unsafe { click_command_builder_set_help(builder, oversized_view) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        assert_eq!(
            unsafe { click_command_builder_set_help(builder, view("still usable")) },
            CLICK_OK
        );

        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        unsafe { click_command_destroy(&mut command) };
    }

    #[test]
    fn aggregate_depth_is_rejected_before_core_graph_recursion() {
        // SAFETY: The test constructs and transfers only family-owned handles.
        let mut current = unsafe {
            let mut builder = ptr::null_mut();
            assert_eq!(
                click_command_builder_new(view("leaf"), &mut builder),
                CLICK_OK
            );
            let mut command = ptr::null_mut();
            assert_eq!(
                click_command_builder_finish(&mut builder, &mut command),
                CLICK_OK
            );
            command
        };
        for depth in 2..=CLICK_GRAPH_MAX_DEPTH {
            let name = format!("group-{depth}");
            let mut group = ptr::null_mut();
            assert_eq!(
                unsafe { click_group_builder_new(view(&name), &mut group) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_group_builder_add_command(group, current) },
                CLICK_OK
            );
            unsafe { click_command_destroy(&mut current) };
            assert_eq!(
                unsafe { click_group_builder_finish(&mut group, &mut current) },
                CLICK_OK
            );
        }

        let mut overflow = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("overflow"), &mut overflow) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_group_builder_add_command(overflow, current) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        unsafe {
            click_group_builder_destroy(&mut overflow);
            click_command_destroy(&mut current);
        }
    }

    #[test]
    fn descriptor_receipts_and_snapshot_outputs_are_transactional() {
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("leaf"), &mut builder) },
            CLICK_OK
        );
        let malformed_names = [view("--flag")];
        let mut malformed = bool_option(&malformed_names, None, 0);
        malformed.reserved[0] = 1;
        assert_eq!(
            unsafe { click_command_builder_add_option(builder, malformed) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        malformed.reserved = [0; 4];
        malformed.required = 2;
        assert_eq!(
            unsafe { click_command_builder_add_option(builder, malformed) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let invalid_utf8 = [0xff];
        malformed.required = 0;
        let invalid_name = [ClickStr {
            data: invalid_utf8.as_ptr(),
            len: 1,
        }];
        malformed.names = invalid_name.as_ptr();
        assert_eq!(
            unsafe { click_command_builder_add_option(builder, malformed) },
            crate::CLICK_ERROR_INVALID_UTF8
        );

        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        let mut live = ClickBuffer::from_vec(vec![1]);
        let live_data = live.data;
        assert_eq!(
            unsafe { click_command_snapshot(command, &mut live) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(live.data, live_data);
        unsafe {
            crate::click_buffer_free(&mut live);
            click_command_destroy(&mut command);
        }
    }

    #[test]
    fn command_configuration_is_atomic_and_projects_every_builder_flag() {
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("configured"), &mut builder) },
            CLICK_OK
        );
        let present = CLICK_COMMAND_CONFIG_HELP
            | CLICK_COMMAND_CONFIG_EPILOG
            | CLICK_COMMAND_CONFIG_SHORT_HELP
            | CLICK_COMMAND_CONFIG_OPTIONS_METAVAR
            | CLICK_COMMAND_CONFIG_DEPRECATED
            | CLICK_COMMAND_CONFIG_ADD_HELP_OPTION
            | CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP
            | CLICK_COMMAND_CONFIG_HIDDEN
            | CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS
            | CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS
            | CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS;
        let flags = CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP
            | CLICK_COMMAND_CONFIG_HIDDEN
            | CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS
            | CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS;
        let config = ClickCommandConfigInput {
            present,
            flags,
            help: view("full help"),
            epilog: view("epilog"),
            short_help: view("short"),
            options_metavar: view("[FLAGS]"),
            deprecated: view("use configured-v2"),
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, config) },
            CLICK_OK
        );
        let malformed = ClickCommandConfigInput {
            present: 0,
            help: view("hidden omitted payload"),
            ..ClickCommandConfigInput::default()
        };
        for malformed in [
            malformed,
            ClickCommandConfigInput {
                present: 1 << 63,
                ..ClickCommandConfigInput::default()
            },
            ClickCommandConfigInput {
                flags: CLICK_COMMAND_CONFIG_HIDDEN,
                ..ClickCommandConfigInput::default()
            },
            ClickCommandConfigInput {
                reserved: [1, 0, 0, 0],
                ..ClickCommandConfigInput::default()
            },
        ] {
            assert_eq!(
                unsafe { click_command_builder_configure(builder, malformed) },
                CLICK_ERROR_INVALID_ARGUMENT
            );
        }
        let null_nonzero = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP,
            help: ClickStr {
                data: ptr::null(),
                len: 1,
            },
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, null_nonzero) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let invalid_utf8_bytes = [0xff];
        let invalid_utf8 = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP,
            help: ClickStr {
                data: invalid_utf8_bytes.as_ptr(),
                len: 1,
            },
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, invalid_utf8) },
            crate::CLICK_ERROR_INVALID_UTF8
        );
        let nul_text = "invalid\0help";
        let nul = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP,
            help: view(nul_text),
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, nul) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let oversized = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP,
            help: ClickStr {
                data: ptr::dangling(),
                len: CLICK_GRAPH_MAX_COPIED_BYTES + 1,
            },
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, oversized) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        let aggregate_bytes = vec![b'x'; CLICK_GRAPH_MAX_COPIED_BYTES as usize / 2 + 1];
        let aggregate_view = ClickStr {
            data: aggregate_bytes.as_ptr(),
            len: aggregate_bytes.len() as u64,
        };
        let aggregate = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP | CLICK_COMMAND_CONFIG_EPILOG,
            help: aggregate_view,
            epilog: aggregate_view,
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(builder, aggregate) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        let declared = unsafe { (*command).command.declared_command() };
        assert_eq!(declared.help.as_deref(), Some("full help"));
        assert_eq!(declared.epilog.as_deref(), Some("epilog"));
        assert_eq!(declared.short_help.as_deref(), Some("short"));
        assert_eq!(declared.options_metavar, "[FLAGS]");
        assert_eq!(declared.deprecated.as_deref(), Some("use configured-v2"));
        assert!(!declared.add_help_option);
        assert!(declared.no_args_is_help);
        assert!(declared.hidden);
        assert!(declared.allow_extra_args);
        assert!(!declared.allow_interspersed_args);
        assert!(declared.ignore_unknown_options);
        unsafe { click_command_destroy(&mut command) };

        let mut clear_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("clear"), &mut clear_builder) },
            CLICK_OK
        );
        let initial = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP | CLICK_COMMAND_CONFIG_DEPRECATED,
            help: view("temporary"),
            deprecated: view("temporary"),
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(clear_builder, initial) },
            CLICK_OK
        );
        let explicit_empty = view("");
        assert!(!explicit_empty.data.is_null());
        let clear = ClickCommandConfigInput {
            present: CLICK_COMMAND_CONFIG_HELP | CLICK_COMMAND_CONFIG_DEPRECATED,
            help: ClickStr::default(),
            deprecated: explicit_empty,
            ..ClickCommandConfigInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_configure(clear_builder, clear) },
            CLICK_OK
        );
        let mut cleared = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut clear_builder, &mut cleared) },
            CLICK_OK
        );
        let declared = unsafe { (*cleared).command.declared_command() };
        assert!(declared.help.is_none());
        assert_eq!(declared.deprecated.as_deref(), Some(""));
        unsafe { click_command_destroy(&mut cleared) };
    }

    #[test]
    fn set_help_uses_atomic_config_validation_and_exact_empty_semantics() {
        let nul = view("bad\0help");
        let empty = view("");
        assert!(!empty.data.is_null());

        let mut command_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("command-help"), &mut command_builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_help(command_builder, view("before")) },
            CLICK_OK
        );
        let command_bytes = unsafe { (*command_builder).copied_bytes };
        assert_eq!(
            unsafe { click_command_builder_set_help(command_builder, nul) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { (*command_builder).help.as_deref() },
            Some("before")
        );
        assert_eq!(unsafe { (*command_builder).copied_bytes }, command_bytes);
        assert_eq!(
            unsafe { click_command_builder_set_help(command_builder, empty) },
            CLICK_OK
        );
        assert_eq!(unsafe { (*command_builder).help.as_deref() }, Some(""));
        assert_eq!(
            unsafe { click_command_builder_set_help(command_builder, ClickStr::default()) },
            CLICK_OK
        );
        assert!(unsafe { (*command_builder).help.is_none() });
        unsafe { click_command_builder_destroy(&mut command_builder) };

        let mut group_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("group-help"), &mut group_builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_group_builder_set_help(group_builder, view("before")) },
            CLICK_OK
        );
        let group_bytes = unsafe { (*group_builder).copied_bytes };
        let retained_bytes = unsafe { (*group_builder).retained_bytes };
        assert_eq!(
            unsafe { click_group_builder_set_help(group_builder, nul) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(unsafe { (*group_builder).help.as_deref() }, Some("before"));
        assert_eq!(unsafe { (*group_builder).copied_bytes }, group_bytes);
        assert_eq!(unsafe { (*group_builder).retained_bytes }, retained_bytes);
        assert_eq!(
            unsafe { click_group_builder_set_help(group_builder, empty) },
            CLICK_OK
        );
        assert_eq!(unsafe { (*group_builder).help.as_deref() }, Some(""));
        assert_eq!(
            unsafe { click_group_builder_set_help(group_builder, ClickStr::default()) },
            CLICK_OK
        );
        assert!(unsafe { (*group_builder).help.is_none() });
        unsafe { click_group_builder_destroy(&mut group_builder) };
    }

    #[test]
    fn group_configuration_and_alias_registrations_are_owned_and_canonical() {
        let mut child_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("native"), &mut child_builder) },
            CLICK_OK
        );
        let mut child = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut child_builder, &mut child) },
            CLICK_OK
        );

        let mut group = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("root"), &mut group) },
            CLICK_OK
        );
        let group_config = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_HELP
                | CLICK_GROUP_CONFIG_EPILOG
                | CLICK_GROUP_CONFIG_SHORT_HELP
                | CLICK_GROUP_CONFIG_DEPRECATED
                | CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR
                | CLICK_GROUP_CONFIG_ADD_HELP_OPTION
                | CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP
                | CLICK_GROUP_CONFIG_HIDDEN
                | CLICK_GROUP_CONFIG_CHAIN
                | CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND
                | CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            flags: CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP
                | CLICK_GROUP_CONFIG_HIDDEN
                | CLICK_GROUP_CONFIG_CHAIN
                | CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND,
            help: view("group help"),
            epilog: view("group epilog"),
            short_help: view("group short"),
            deprecated: view("group deprecated"),
            subcommand_metavar: view("TASK [ARGS]..."),
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, group_config) },
            CLICK_OK
        );
        let contradictory = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND
                | CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            flags: CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND
                | CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, contradictory) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let nul_metavar = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR,
            subcommand_metavar: view("TASK\0BAD"),
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, nul_metavar) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let null_nonzero = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_HELP,
            help: ClickStr {
                data: ptr::null(),
                len: 1,
            },
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, null_nonzero) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let invalid_utf8_bytes = [0xff];
        let invalid_utf8_config = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_HELP,
            help: ClickStr {
                data: invalid_utf8_bytes.as_ptr(),
                len: 1,
            },
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, invalid_utf8_config) },
            crate::CLICK_ERROR_INVALID_UTF8
        );
        let unknown_present = ClickGroupConfigInput {
            present: 1_u64 << 63,
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, unknown_present) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let flag_without_presence = ClickGroupConfigInput {
            flags: CLICK_GROUP_CONFIG_HIDDEN,
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, flag_without_presence) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let reserved_config = ClickGroupConfigInput {
            reserved: [1, 0, 0, 0],
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(group, reserved_config) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let missing_aliases = ClickCommandRegistrationInput {
            name: view("missing"),
            aliases: ptr::null(),
            aliases_len: 1,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe { click_group_builder_add_command_registration(group, child, missing_aliases) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let reserved_registration = ClickCommandRegistrationInput {
            name: view("reserved"),
            reserved: [1, 0, 0, 0],
            ..ClickCommandRegistrationInput::default()
        };
        assert_eq!(
            unsafe {
                click_group_builder_add_command_registration(group, child, reserved_registration)
            },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let malformed_alias = [ClickStr {
            data: ptr::null(),
            len: 1,
        }];
        let malformed_registration = ClickCommandRegistrationInput {
            name: view("malformed"),
            aliases: malformed_alias.as_ptr(),
            aliases_len: 1,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe {
                click_group_builder_add_command_registration(group, child, malformed_registration)
            },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let invalid_utf8 = [0xff_u8];
        let invalid_alias = [ClickStr {
            data: invalid_utf8.as_ptr(),
            len: 1,
        }];
        let invalid_registration = ClickCommandRegistrationInput {
            name: view("invalid-utf8"),
            aliases: invalid_alias.as_ptr(),
            aliases_len: 1,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe {
                click_group_builder_add_command_registration(group, child, invalid_registration)
            },
            crate::CLICK_ERROR_INVALID_UTF8
        );
        let nul_aliases = [view("bad\0alias")];
        let nul_registration = ClickCommandRegistrationInput {
            name: view("nul-alias"),
            aliases: nul_aliases.as_ptr(),
            aliases_len: 1,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe { click_group_builder_add_command_registration(group, child, nul_registration) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let oversized_aliases = ClickCommandRegistrationInput {
            name: view("oversized"),
            aliases: ptr::dangling(),
            aliases_len: CLICK_GRAPH_MAX_CHILDREN + 1,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe {
                click_group_builder_add_command_registration(group, child, oversized_aliases)
            },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        let duplicate_aliases = [view("duplicate"), view("duplicate")];
        let duplicate_registration = ClickCommandRegistrationInput {
            name: view("primary"),
            aliases: duplicate_aliases.as_ptr(),
            aliases_len: duplicate_aliases.len() as u64,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe {
                click_group_builder_add_command_registration(group, child, duplicate_registration)
            },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let aliases = [view("n"), view("native-alias")];
        let registration = ClickCommandRegistrationInput {
            name: view("run"),
            aliases: aliases.as_ptr(),
            aliases_len: aliases.len() as u64,
            reserved: [0; 4],
        };
        assert_eq!(
            unsafe { click_group_builder_add_command_registration(group, child, registration) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_group_builder_add_command_registration(group, child, registration) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let expected_retained_bytes = unsafe { (*group).retained_bytes };
        assert_eq!(unsafe { (*group).node_count }, 2);
        assert_eq!(unsafe { (*group).parameter_count }, 0);
        assert_eq!(unsafe { (*group).max_child_depth }, 1);
        unsafe { click_command_destroy(&mut child) };
        let mut root = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_finish(&mut group, &mut root) },
            CLICK_OK
        );
        let declared = unsafe { (*root).command.declared_command() };
        assert_eq!(declared.help.as_deref(), Some("group help"));
        assert_eq!(declared.epilog.as_deref(), Some("group epilog"));
        assert_eq!(declared.short_help.as_deref(), Some("group short"));
        assert_eq!(declared.deprecated.as_deref(), Some("group deprecated"));
        assert!(!declared.add_help_option);
        assert!(declared.no_args_is_help);
        assert!(declared.hidden);

        let artifact = SnapshotArtifact::from_command(
            unsafe { (*root).command.as_ref() },
            SnapshotLimits::default(),
        )
        .unwrap();
        let click::SnapshotDocument::Command(snapshot) =
            artifact.decode(SnapshotLimits::default()).unwrap()
        else {
            panic!("command snapshot")
        };
        let names = snapshot
            .registrations
            .iter()
            .map(|registration| registration.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["run", "n", "native-alias"]);
        assert_eq!(snapshot.nodes.len(), 2);
        assert!(snapshot
            .registrations
            .iter()
            .all(|registration| registration.target_id == 2));
        assert_eq!(unsafe { (*root).metrics.depth }, 2);
        assert_eq!(unsafe { (*root).metrics.nodes }, 2);
        assert_eq!(unsafe { (*root).metrics.parameters }, 0);
        assert_eq!(
            unsafe { (*root).metrics.retained_bytes },
            expected_retained_bytes
        );
        unsafe { click_command_destroy(&mut root) };

        let mut cross_call = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("cross-call"), &mut cross_call) },
            CLICK_OK
        );
        let enable_invoke = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND,
            flags: CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND,
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(cross_call, enable_invoke) },
            CLICK_OK
        );
        let require_subcommand = ClickGroupConfigInput {
            present: CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            flags: CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            ..ClickGroupConfigInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_configure(cross_call, require_subcommand) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(unsafe { (*cross_call).invoke_without_command });
        assert_eq!(unsafe { (*cross_call).subcommand_required }, None);
        unsafe { click_group_builder_destroy(&mut cross_call) };
    }

    #[test]
    fn generic_descriptors_and_explicit_help_options_commit_atomically() {
        let mut command_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("typed"), &mut command_builder) },
            CLICK_OK
        );

        let range_names = [view("--count"), view("-c")];
        let range = ClickOptionInput {
            names: range_names.as_ptr(),
            names_len: range_names.len() as u64,
            type_: ClickParameterTypeInput {
                tag: crate::CLICK_PARAMETER_TYPE_INT_RANGE,
                flags: crate::CLICK_PARAMETER_TYPE_BOUND_MIN
                    | crate::CLICK_PARAMETER_TYPE_BOUND_MAX,
                integer_min: 1,
                integer_max: 3,
                ..ClickParameterTypeInput::default()
            },
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_option(command_builder, range) },
            CLICK_OK
        );

        let shared_dest_names = [view("--total")];
        let shared_dest = ClickOptionInput {
            names: shared_dest_names.as_ptr(),
            names_len: 1,
            dest: ClickOptionalStr {
                present: 1,
                value: view("count"),
                ..ClickOptionalStr::default()
            },
            type_: ClickParameterTypeInput {
                tag: crate::CLICK_PARAMETER_TYPE_INT,
                ..ClickParameterTypeInput::default()
            },
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_option(command_builder, shared_dest) },
            CLICK_OK
        );
        let duplicate_spelling_names = [view("--count")];
        let duplicate_spelling = ClickOptionInput {
            names: duplicate_spelling_names.as_ptr(),
            names_len: 1,
            dest: ClickOptionalStr {
                present: 1,
                value: view("different"),
                ..ClickOptionalStr::default()
            },
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_option(command_builder, duplicate_spelling) },
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let tuple_elements = [
            crate::CLICK_PARAMETER_TYPE_STRING,
            crate::CLICK_PARAMETER_TYPE_INT,
        ];
        let tuple_argument = ClickArgumentInput {
            name: view("pair"),
            type_: ClickParameterTypeInput {
                tag: crate::CLICK_PARAMETER_TYPE_TUPLE,
                tuple_elements: tuple_elements.as_ptr(),
                tuple_elements_len: tuple_elements.len() as u64,
                ..ClickParameterTypeInput::default()
            },
            nargs_count: 2,
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_argument(command_builder, tuple_argument) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_add_argument(command_builder, tuple_argument) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let colliding_destination_argument = ClickArgumentInput {
            name: view("count"),
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe {
                click_command_builder_add_argument(command_builder, colliding_destination_argument)
            },
            CLICK_ERROR_INVALID_ARGUMENT
        );

        let help_names = [view("--assist"), view("-h")];
        let help_option = ClickOptionInput {
            names: help_names.as_ptr(),
            names_len: help_names.len() as u64,
            help: ClickOptionalStr {
                present: 1,
                value: view("Show help"),
                ..ClickOptionalStr::default()
            },
            flag_value: ClickOptionalStr {
                present: 1,
                value: view("true"),
                ..ClickOptionalStr::default()
            },
            action: crate::CLICK_OPTION_ACTION_FLAG,
            eager: 1,
            ..ClickOptionInput::default()
        };
        let colliding_help_names = [view("--count")];
        let colliding_help = ClickOptionInput {
            names: colliding_help_names.as_ptr(),
            names_len: 1,
            flag_value: ClickOptionalStr {
                present: 1,
                value: view("true"),
                ..ClickOptionalStr::default()
            },
            action: crate::CLICK_OPTION_ACTION_FLAG,
            eager: 1,
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_set_help_option(command_builder, colliding_help) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { click_command_builder_set_help_option(command_builder, help_option) },
            CLICK_OK
        );
        let copied_bytes = unsafe { (*command_builder).copied_bytes };
        let option_count = unsafe { (*command_builder).options.len() };
        let argument_count = unsafe { (*command_builder).arguments.len() };
        let original_help_names = unsafe {
            (*command_builder)
                .help_option
                .as_ref()
                .expect("explicit help")
                .names
                .clone()
        };

        let mut malformed_help = help_option;
        malformed_help.eager = 0;
        assert_eq!(
            unsafe { click_command_builder_set_help_option(command_builder, malformed_help) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let missing_choice = ClickParameterTypeInput {
            tag: crate::CLICK_PARAMETER_TYPE_CHOICE,
            strings: ptr::null(),
            strings_len: 1,
            ..ClickParameterTypeInput::default()
        };
        let malformed_names = [view("--malformed")];
        let malformed_option = ClickOptionInput {
            names: malformed_names.as_ptr(),
            names_len: 1,
            type_: missing_choice,
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_option(command_builder, malformed_option) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        assert_eq!(unsafe { (*command_builder).copied_bytes }, copied_bytes);
        assert_eq!(unsafe { (*command_builder).options.len() }, option_count);
        assert_eq!(
            unsafe { (*command_builder).arguments.len() },
            argument_count
        );
        assert_eq!(
            unsafe {
                &(*command_builder)
                    .help_option
                    .as_ref()
                    .expect("preserved help")
                    .names
            },
            &original_help_names
        );

        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut command_builder, &mut command) },
            CLICK_OK
        );
        assert_eq!(unsafe { (*command).metrics.parameters }, 3);
        SnapshotArtifact::from_command(
            unsafe { (*command).command.as_ref() },
            SnapshotLimits::default(),
        )
        .expect("shared-destination options remain snapshot-safe");

        let mut group_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("typed-root"), &mut group_builder) },
            CLICK_OK
        );
        let root_names = [view("--root-count")];
        let root_option = ClickOptionInput {
            names: root_names.as_ptr(),
            names_len: 1,
            type_: ClickParameterTypeInput {
                tag: crate::CLICK_PARAMETER_TYPE_INT,
                ..ClickParameterTypeInput::default()
            },
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_add_option(group_builder, root_option) },
            CLICK_OK
        );
        let root_argument = ClickArgumentInput {
            name: view("root-value"),
            required: 0,
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_add_argument(group_builder, root_argument) },
            CLICK_OK
        );
        let colliding_root_names = [view("--other-root")];
        let colliding_root_option = ClickOptionInput {
            names: colliding_root_names.as_ptr(),
            names_len: 1,
            dest: ClickOptionalStr {
                present: 1,
                value: view("root-value"),
                ..ClickOptionalStr::default()
            },
            type_: ClickParameterTypeInput {
                tag: crate::CLICK_PARAMETER_TYPE_BOOL,
                ..ClickParameterTypeInput::default()
            },
            action: crate::CLICK_OPTION_ACTION_BOOL_FLAG,
            ..ClickOptionInput::default()
        };
        assert_eq!(
            unsafe { click_group_builder_add_option(group_builder, colliding_root_option) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { click_group_builder_set_help_option(group_builder, help_option) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_group_builder_add_command(group_builder, command) },
            CLICK_OK
        );
        unsafe { click_command_destroy(&mut command) };
        let mut root = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_finish(&mut group_builder, &mut root) },
            CLICK_OK
        );
        assert_eq!(unsafe { (*root).metrics.parameters }, 5);
        unsafe { click_command_destroy(&mut root) };
    }

    #[test]
    fn snapshot_limit_receipt_is_distinct_and_output_remains_neutral() {
        let mut group = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("root"), &mut group) },
            CLICK_OK
        );
        let large_help = vec![b'x'; CLICK_GRAPH_MAX_COPIED_BYTES as usize - 32];
        let help = ClickStr {
            data: large_help.as_ptr(),
            len: large_help.len() as u64,
        };
        for index in 0..5 {
            let name = format!("leaf-{index}");
            let mut builder = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_new(view(&name), &mut builder) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_command_builder_set_help(builder, help) },
                CLICK_OK
            );
            let mut child = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_finish(&mut builder, &mut child) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_group_builder_add_command(group, child) },
                CLICK_OK
            );
            unsafe { click_command_destroy(&mut child) };
        }
        let mut root = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_finish(&mut group, &mut root) },
            CLICK_OK
        );
        let mut snapshot = ClickBuffer::default();
        assert_eq!(
            unsafe { click_command_snapshot(root, &mut snapshot) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        assert!(snapshot.data.is_null());
        assert_eq!(snapshot.len, 0);
        unsafe { click_command_destroy(&mut root) };
    }
}
