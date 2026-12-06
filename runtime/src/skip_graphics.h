#pragma once

#include <algorithm>
#include <cstddef>
#include <string>
#include <string_view>
#include <vector>

namespace leonida::skip_graphics {

inline std::vector<std::string> parse_list(std::string_view text) {
    std::vector<std::string> out;
    for (std::size_t at = 0; at <= text.size();) {
        const std::size_t end = std::min(text.find(',', at), text.size());
        if (end > at) out.emplace_back(text.substr(at, end - at));
        at = end + 1;
    }
    return out;
}

inline bool matches(std::string_view name, const std::vector<std::string>& parts) {
    for (const std::string& part : parts)
        if (part == "all" || part == "*" || name.find(part) != std::string_view::npos) return true;
    return false;
}

}  // namespace leonida::skip_graphics
