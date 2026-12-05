#pragma once

#include <cstdint>

namespace fixture {

std::int64_t combine(std::int64_t left, std::int64_t right);

class Record {
public:
    explicit Record(std::int64_t initial);
    ~Record() noexcept;

    void add(std::int64_t amount);
    std::int64_t value() const;
    std::int64_t fail() const;

private:
    std::int64_t* values_;
};

}
