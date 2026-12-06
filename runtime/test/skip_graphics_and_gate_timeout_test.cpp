// Host unit tests for LEONIDA_SKIP_GRAPHICS (src/skip_graphics.h) and LEONIDA_GATE_TIMEOUT_MS (src/gate_timeout.h).
// No GPU, no Win32, no game data.
#include <cstdint>
#include <cstdio>
#include <vector>

#include "../src/gate_timeout.h"
#include "../src/skip_graphics.h"

namespace {

int g_failed = 0;

void check(bool ok, const char* what) {
    std::printf("%s %s\n", ok ? "ok   " : "FAIL ", what);
    if (!ok) ++g_failed;
}

}  // namespace

int main() {
    namespace sg = leonida::skip_graphics;
    namespace gt = leonida::gate_timeout;

    // 1. LEONIDA_SKIP_GRAPHICS parsing and matching.
    {
        const auto empty = sg::parse_list("");
        check(empty.empty(), "skip_graphics: empty string yields no parts");
        check(!sg::matches("shader_a", empty), "skip_graphics: empty list matches nothing");

        const auto all = sg::parse_list("all");
        check(sg::matches("anything_at_all", all), "skip_graphics: 'all' matches any name");

        const auto star = sg::parse_list("*");
        check(sg::matches("anything_at_all", star), "skip_graphics: '*' matches any name");

        const auto trailing = sg::parse_list("alpha_mesh,beta_pass,");
        check(trailing.size() == 2, "skip_graphics: trailing comma ignored");
        check(sg::matches("my_alpha_mesh_01", trailing), "skip_graphics: substring matches first entry");
        check(sg::matches("beta_pass", trailing), "skip_graphics: exact name matches second entry");
        check(!sg::matches("gamma_other", trailing), "skip_graphics: non-matching name is not skipped");

        const auto messy = sg::parse_list(",,foo,,bar,");
        check(messy.size() == 2 && messy[0] == "foo" && messy[1] == "bar",
              "skip_graphics: leading and repeated commas ignored");
        check(!sg::matches("baz", messy), "skip_graphics: non-matching name rejected with repeated commas");
    }

    // 2. LEONIDA_GATE_TIMEOUT_MS parsing.
    {
        check(gt::parse_ms(nullptr) == 0, "gate_timeout: null is off (0)");
        check(gt::parse_ms("") == 0, "gate_timeout: empty is off (0)");
        check(gt::parse_ms("0") == 0, "gate_timeout: '0' is off (0)");
        check(gt::parse_ms("60000") == 60000, "gate_timeout: '60000' parses to 60000");
        check(gt::parse_ms("-10") == 0, "gate_timeout: negative value rejected");
        check(gt::parse_ms(" 100") == 0, "gate_timeout: leading space rejected");
        check(gt::parse_ms("100ms") == 0, "gate_timeout: trailing text rejected");
        check(gt::parse_ms("abc") == 0, "gate_timeout: non-numeric text rejected");
    }

    // 3. LEONIDA_GATE_TIMEOUT_MS FIFO selection and action-front guard.
    {
        const int q1 = 1, q2 = 2, q3 = 3;

        // Disabled (timeout == 0) never releases anything.
        const std::vector<gt::Entry> single = {{&q1, false, 1000}};
        check(gt::choose_fifo_gate(single, 100000, 0) == single.size(),
              "gate_timeout: timeout 0 never releases a gate");

        // Under timeout: nothing released.
        check(gt::choose_fifo_gate(single, 59999, 60000) == single.size(),
              "gate_timeout: gate younger than timeout is not released");

        // At/past timeout: front non-action gate released.
        check(gt::choose_fifo_gate(single, 61000, 60000) == 0,
              "gate_timeout: front non-action gate past timeout is released");

        // FIFO guard: if a queue's front gate is NOT past timeout, a later gate on the same queue
        // is never released out of order (even if its held_ms were older).
        const std::vector<gt::Entry> same_queue = {
            {&q1, false, 50000},  // front of q1, age 20s (< 60s)
            {&q1, false, 1000},   // behind front of q1, age 69s (>= 60s) — MUST NOT be chosen
        };
        check(gt::choose_fifo_gate(same_queue, 70000, 60000) == same_queue.size(),
              "gate_timeout: non-front gate on same queue is never released ahead of front");

        // Action-front guard: a queue whose front gate is an action is marked seen before the action
        // check, so neither the action nor any later non-action gate on that queue is a candidate.
        const std::vector<gt::Entry> action_front = {
            {&q1, true, 1000},    // front of q1 is an action (age 99s) — never timed out
            {&q1, false, 2000},   // behind q1's action (age 98s) — MUST NOT bypass the action
            {&q2, false, 30000},  // front of q2 (age 70s >= 60s) — eligible
        };
        check(gt::choose_fifo_gate(action_front, 100000, 60000) == 2,
              "gate_timeout: queue with action at front is skipped (including gates behind it)");

        // Only action-front queue present -> none eligible.
        const std::vector<gt::Entry> only_action_queue = {
            {&q1, true, 1000},
            {&q1, false, 2000},
        };
        check(gt::choose_fifo_gate(only_action_queue, 100000, 60000) == only_action_queue.size(),
              "gate_timeout: no release when only queue has an action at front");

        // Multiple queues: picks the oldest eligible front-most non-action gate.
        const std::vector<gt::Entry> multi_queue = {
            {&q1, false, 25000},  // age 75s
            {&q2, false, 10000},  // age 90s (oldest)
            {&q3, false, 20000},  // age 80s
            {&q2, false, 5000},   // behind q2 front (ignored)
        };
        check(gt::choose_fifo_gate(multi_queue, 100000, 60000) == 1,
              "gate_timeout: picks oldest eligible front-most gate across queues");
    }

    if (g_failed) {
        std::printf("FAILED: %d check(s)\n", g_failed);
        return 1;
    }
    std::printf("ALL PASSED\n");
    return 0;
}
