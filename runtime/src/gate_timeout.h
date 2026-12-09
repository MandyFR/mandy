#pragma once

#include <cerrno>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <span>
#include <vector>

namespace leonida::gate_timeout {

struct Entry {
    const void* queue = nullptr;
    bool action = false;
    std::uint64_t held_ms = 0;
};

inline std::uint64_t parse_ms(const char* text) {
    if (!text || !*text) return 0;
    if (*text < '0' || *text > '9') return 0;
    errno = 0;
    char* end = nullptr;
    const unsigned long long value = std::strtoull(text, &end, 10);
    if (errno != 0 || !end || *end != '\0') return 0;
    return static_cast<std::uint64_t>(value);
}

// Returns the index of the oldest eligible front-most non-action gate whose age >= timeout_ms,
// or gates.size() if none qualifies.
// Only the first (lowest fence value) gate on each queue is considered so Vulkan timeline
// semaphores are never signaled out of order; if a queue's front gate is an action, that queue
// is marked seen and skipped so later gates on the same queue are never released ahead of it.
inline std::size_t choose_fifo_gate(std::span<const Entry> gates, std::uint64_t now_ms, std::uint64_t timeout_ms) {
    if (timeout_ms == 0 || gates.empty()) return gates.size();
    std::vector<const void*> seen_queues;
    std::size_t oldest = gates.size();
    std::uint64_t oldest_age = 0;
    for (std::size_t i = 0; i < gates.size(); ++i) {
        const void* q = gates[i].queue;
        bool seen = false;
        for (const void* sq : seen_queues)
            if (sq == q) {
                seen = true;
                break;
            }
        if (seen) continue;
        seen_queues.push_back(q);
        if (gates[i].action) continue;
        const std::uint64_t age = now_ms >= gates[i].held_ms ? (now_ms - gates[i].held_ms) : 0;
        if (age >= timeout_ms && (oldest == gates.size() || age > oldest_age)) {
            oldest = i;
            oldest_age = age;
        }
    }
    return oldest;
}

}  // namespace leonida::gate_timeout
