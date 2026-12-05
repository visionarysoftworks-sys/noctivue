#include "record.hpp"

namespace fixture {

std::int64_t combine(std::int64_t left, std::int64_t right) {
    return left + right;
}

Record::Record(std::int64_t initial) : values_(new std::int64_t[2]) {
    values_[0] = initial;
    values_[1] = initial;
}

Record::~Record() noexcept {
    delete[] values_;
}

void Record::add(std::int64_t amount) {
    values_[0] += amount;
    values_[1] += amount;
}

std::int64_t Record::value() const {
    return values_[0] + values_[1];
}

std::int64_t Record::fail() const {
    throw 7;
}

}
