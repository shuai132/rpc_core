#pragma once

#include <tuple>

namespace rpc_core {

namespace detail {

template <typename T>
struct is_std_pair : std::false_type {};

template <typename... Args>
struct is_std_pair<std::pair<Args...>> : std::true_type {};

}  // namespace detail

template <typename T, typename std::enable_if<detail::is_std_pair<T>::value, int>::type = 0>
inline serialize_oarchive& operator>>(const T& t, serialize_oarchive& oa) {
  std::tie(t.first, t.second) >> oa;
  return oa;
}

template <typename T,
          typename std::enable_if<detail::is_std_pair<T>::value &&
                                      !std::is_const<typename std::remove_reference<typename T::first_type>::type>::value &&
                                      !std::is_const<typename std::remove_reference<typename T::second_type>::type>::value,
                                  int>::type = 0>
serialize_iarchive& operator<<(T& t, serialize_iarchive& ia) {
  using first_type = detail::remove_cvref_t<typename T::first_type>;
  using second_type = detail::remove_cvref_t<typename T::second_type>;
  std::tuple<first_type, second_type> tup;
  tup << ia;
  if (ia.error) return ia;
  t.first = std::move(std::get<0>(tup));
  t.second = std::move(std::get<1>(tup));
  return ia;
}

}  // namespace rpc_core
