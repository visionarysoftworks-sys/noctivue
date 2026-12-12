#include <cstdlib>
#include "include/check.hpp"

namespace check {
int value(int input) {
    if (input != 42) {
        std::abort();
    }
    return input;
}
}
