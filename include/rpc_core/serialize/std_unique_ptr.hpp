#pragma once

#include <memory>

namespace rpc_core {

namespace detail {

template <typename T>
struct is_std_unique_ptr : std::false_type {};

template <typename T>
struct is_std_unique_ptr<std::unique_ptr<T>> : std::integral_constant<bool, !std::is_array<T>::value> {};

}  // namespace detail

template <typename T, typename std::enable_if<detail::is_std_unique_ptr<T>::value, int>::type = 0>
inline serialize_oarchive& operator>>(const T& t, serialize_oarchive& oa) {
  if (t != nullptr) {
    true >> oa;
    *t >> oa;
  } else {
    false >> oa;
  }
  return oa;
}

template <typename T, typename std::enable_if<detail::is_std_unique_ptr<T>::value, int>::type = 0>
inline serialize_iarchive& operator<<(T& t, serialize_iarchive& ia) {
  bool notnull;
  notnull << ia;
  if (ia.error) return ia;
  if (notnull) {
    using Type = typename T::element_type;
    t.reset(new Type{});
    *t << ia;
  } else {
    t.reset();
  }
  return ia;
}

}  // namespace rpc_core
