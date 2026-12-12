#pragma once

#include <limits>
#include <type_traits>

namespace rpc_core {

template <typename T, typename std::enable_if<std::is_enum<T>::value, int>::type = 0>
inline serialize_oarchive& operator>>(const T& t, serialize_oarchive& oa) {
  using Underlying = typename std::underlying_type<T>::type;
  using Integer = typename std::conditional<std::is_signed<Underlying>::value, intmax_t, uintmax_t>::type;
  detail::auto_size_type<Integer> impl(static_cast<Underlying>(t));
  impl >> oa;
  return oa;
}

template <typename T, typename std::enable_if<std::is_enum<T>::value, int>::type = 0>
inline serialize_iarchive& operator<<(T& t, serialize_iarchive& ia) {
  using Underlying = typename std::underlying_type<T>::type;
  using Integer = typename std::conditional<std::is_signed<Underlying>::value, intmax_t, uintmax_t>::type;
  detail::auto_size_type<Integer> impl;
  impl << ia;
  if (ia.error) return ia;
  const auto value = impl.value;
  if (value < (std::numeric_limits<Underlying>::min)() || value > (std::numeric_limits<Underlying>::max)()) {
    ia.error = true;
    return ia;
  }
  t = static_cast<T>(static_cast<Underlying>(value));
  return ia;
}

}  // namespace rpc_core
