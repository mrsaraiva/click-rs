{
  "variables": {
    "click_ffi_include_dir%": "<(module_root_dir)/include",
    "click_ffi_static%": "<(module_root_dir)/../../target/release/libclick_ffi.a"
  },
  "targets": [
    {
      "target_name": "click_native",
      "sources": ["src/addon.cc"],
      "include_dirs": [
        "<!@(node -p \"require('node-addon-api').include\")",
        "<(click_ffi_include_dir)"
      ],
      "defines": ["NAPI_VERSION=10", "NAPI_CPP_EXCEPTIONS"],
      "cflags": ["-Wall", "-Wextra", "-Wpedantic", "-Werror"],
      "cflags_cc": ["-std=c++20", "-fexceptions", "-fno-rtti"],
      "cflags_cc!": ["-fno-exceptions", "-frtti"],
      "libraries": ["<(click_ffi_static)"],
      "conditions": [
        ["OS == 'linux'", {"libraries": ["-lpthread", "-ldl", "-lm"]}],
        ["OS == 'mac'", {
          "xcode_settings": {
            "CLANG_CXX_LANGUAGE_STANDARD": "c++20",
            "GCC_ENABLE_CPP_EXCEPTIONS": "YES",
            "GCC_ENABLE_CPP_RTTI": "NO",
            "WARNING_CFLAGS": ["-Wall", "-Wextra", "-Wpedantic", "-Werror"]
          }
        }]
      ]
    }
  ]
}
