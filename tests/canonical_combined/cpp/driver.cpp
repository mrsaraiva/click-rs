#include "click.hpp"

#include <atomic>
#include <cassert>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <thread>
#include <vector>

static void print_hex(const std::uint8_t *bytes, std::uint64_t length) {
    static constexpr char digits[] = "0123456789abcdef";
    for (std::uint64_t index = 0; index < length; ++index) {
        std::cout << digits[bytes[index] >> 4] << digits[bytes[index] & 15];
    }
}

int main(int argc, char **argv) {
    if (argc != 3 || std::strlen(argv[2]) != 32) {
        std::cerr << "usage: driver success|error RUN_ID\n";
        return 2;
    }
    const bool malformed = std::strcmp(argv[1], "error") == 0;
    if (!malformed && std::strcmp(argv[1], "success") != 0) {
        return 2;
    }

    std::atomic<unsigned> calls{0};
    std::atomic<unsigned> active{0};
    std::atomic<unsigned> maximum_active{0};
    click::callback_adapter adapter = click::callback_adapter::create(
        [&calls, &active, &maximum_active](ClickCallbackContext context) noexcept -> ClickCallbackStatus {
            static constexpr std::uint8_t output[] = "ffi:ok\n";
            calls.fetch_add(1, std::memory_order_relaxed);
            const unsigned now = active.fetch_add(1, std::memory_order_seq_cst) + 1;
            unsigned maximum = maximum_active.load(std::memory_order_seq_cst);
            while (now > maximum &&
                   !maximum_active.compare_exchange_weak(
                       maximum, now, std::memory_order_seq_cst)) {
            }
            for (unsigned attempt = 0; attempt < 64; ++attempt) {
                std::this_thread::yield();
            }
            if (click_callback_output_write(
                    context, CLICK_OUTPUT_STDOUT,
                    ClickBytesView{output, sizeof(output) - 1}) != CLICK_OK) {
                active.fetch_sub(1, std::memory_order_seq_cst);
                return CLICK_CALLBACK_ERROR;
            }
            if (click_callback_value_set(
                    context,
                    ClickValueInput{CLICK_VALUE_I64, 0, 7, {nullptr, 0}}) != CLICK_OK) {
                active.fetch_sub(1, std::memory_order_seq_cst);
                return CLICK_CALLBACK_ERROR;
            }
            active.fetch_sub(1, std::memory_order_seq_cst);
            return CLICK_CALLBACK_OK;
        });
    click::command_builder leaf = click::command_builder::create("probe");
    leaf.add_bool_option("--loud", "Loud output.")
        .add_string_argument("name", "Probe name.")
        .callback(adapter);
    click::command child = leaf.finish();
    click::group_builder group = click::group_builder::create("atlas-ffi-current");
    group.add(child);
    child = click::command{};
    click::command root = group.finish();
    adapter = click::callback_adapter{};

    click::buffer snapshot = root.snapshot();
    click::invocation_result result = malformed
        ? root.invoke({"probe"})
        : root.invoke({"probe", "Ada", "--loud"});
    const auto outcome = result.outcome();
    const auto exit_code = result.exit_code();
    const auto event_count = result.event_count();
    click::buffer stdout_bytes;
    std::int64_t value = 0;
    if (!malformed) {
        stdout_bytes = result.stdout_bytes();
        click::value completed = result.completed_value();
        value = completed.as_i64();
    }

    std::atomic<unsigned> concurrent_successes{0};
    std::atomic<unsigned> ready{0};
    std::atomic<bool> start{false};
    auto invoke_shared = [&]() {
        ready.fetch_add(1, std::memory_order_seq_cst);
        while (!start.load(std::memory_order_seq_cst)) {
            std::this_thread::yield();
        }
        click::invocation_result concurrent = root.invoke({"probe", "Ada", "--loud"});
        if (concurrent.outcome() == CLICK_OUTCOME_COMPLETED) {
            concurrent_successes.fetch_add(1, std::memory_order_relaxed);
        }
    };
    std::thread first(invoke_shared);
    std::thread second(invoke_shared);
    while (ready.load(std::memory_order_seq_cst) != 2) {
        std::this_thread::yield();
    }
    start.store(true, std::memory_order_seq_cst);
    first.join();
    second.join();
    assert(maximum_active.load(std::memory_order_seq_cst) == 1);

    static constexpr std::uint8_t receipt_seed[] = {'x'};
    click::buffer receipt_owner = click::buffer::copy(receipt_seed, sizeof(receipt_seed));
    click::buffer receipt_moved = std::move(receipt_owner);
    unsigned raii_move_receipts =
        receipt_owner.size() == 0 && receipt_moved.size() == sizeof(receipt_seed) ? 1 : 0;

    std::cout << "{\"schema\":1,\"adapter\":\"cpp\",\"run_id\":\"" << argv[2]
              << "\",\"capabilities\":[\"group\",\"bool_option\",\"string_argument\",\"command_callback\",\"ordered_output\",\"command_snapshot\",\"raii_ownership\",\"concurrency\"],"
              << "\"excluded\":[\"aliases\",\"collections\",\"parameter_types_beyond_bool_and_string\",\"interactive_host\",\"structured_completion\"],"
              << "\"graph_snapshot_hex\":\"";
    print_hex(snapshot.data(), snapshot.size());
    std::cout << "\",\"result\":{\"run\":\"main\",\"outcome\":" << outcome
              << ",\"exit_code\":" << exit_code << ",\"event_count\":" << event_count
              << ",\"stdout_hex\":";
    if (malformed) {
        std::cout << "null";
    } else {
        std::cout << '"';
        print_hex(stdout_bytes.data(), stdout_bytes.size());
        std::cout << '"';
    }
    std::cout << ",\"pending_render_slot\":" << (malformed ? "true" : "false")
              << ",\"value_i64\":" << value << "},\"callback_calls\":"
              << calls.load(std::memory_order_relaxed)
              << ",\"concurrent_successes\":"
              << concurrent_successes.load(std::memory_order_relaxed)
              << ",\"callback_max_active\":"
              << maximum_active.load(std::memory_order_relaxed)
              << ",\"raii_move_receipts\":" << raii_move_receipts
              << ",\"evidence_boundary\":[\"wrapper_does_not_expose_event_records\",\"wrapper_does_not_expose_stderr_or_result_snapshots\",\"raw_malformed_receipts_not_constructible\"]}\n";
    return concurrent_successes.load(std::memory_order_relaxed) == 2 ? 0 : 1;
}
