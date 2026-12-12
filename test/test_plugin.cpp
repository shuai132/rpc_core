#include "assert_def.h"
#include "plugin/JsonType.h"
#include "plugin/RawType.h"
#include "plugin/fb/FbMsg_generated.h"
#include "rpc_core/plugin/flatbuffers.hpp"
#include "rpc_core/plugin/json.hpp"
#include "test.h"

namespace rpc_core_test {

void test_plugin() {
  using namespace rpc_core;
  {
    RPC_CORE_LOGI("RawType...");
    RawType a;
    a.id = 1;
    a.name = "test";
    a.age = 18;

    auto payload = serialize(a);
    // payload is not readable
    RPC_CORE_LOGI("RawType: size: %zu", payload.size());

    RawType b;
    deserialize(payload, b);
    ASSERT(a.id == b.id);
    ASSERT(a.name == b.name);
    ASSERT(a.age == b.age);
  }

  {
    RPC_CORE_LOGI("json...");
    nlohmann::json a;
    a["id"] = 1;
    a["name"] = "test";
    a["age"] = 18;

    auto payload = serialize(a);
    RPC_CORE_LOGI("json: %s", payload.c_str());
    RPC_CORE_LOGI("json: size: %zu", payload.size());

    nlohmann::json b;
    deserialize(payload, b);
    ASSERT(b["id"] == a["id"]);
    ASSERT(b["name"] == a["name"]);
    ASSERT(b["age"] == a["age"]);
  }

  {
    RPC_CORE_LOGI("JsonType...");
    JsonType a;
    a.id = 1;
    a.name = "test";
    a.age = 18;

    auto payload = serialize(a);
    RPC_CORE_LOGI("JsonType: %s", payload.c_str());
    RPC_CORE_LOGI("JsonType: size: %zu", payload.size());

    JsonType b;
    deserialize(payload, b);
    ASSERT(b.id == a.id);
    ASSERT(b.name == a.name);
    ASSERT(b.age == a.age);
  }

  {
    RPC_CORE_LOGI("flatbuffers...");
    msg::FbMsgT a;
    a.id = 1;
    a.name = "test";
    a.age = 18;

    auto payload = serialize(a);
    // flatbuffers payload is not readable
    RPC_CORE_LOGI("flatbuffers: size: %zu", payload.size());

    msg::FbMsgT b;
    deserialize(payload, b);
    ASSERT(b.id == a.id);
    ASSERT(b.name == a.name);
    ASSERT(b.age == a.age);

    // Reusing a NativeTable target must clear omitted/empty fields.
    msg::FbMsgT empty;
    empty.id = 2;
    ASSERT(deserialize(serialize(empty), b));
    ASSERT(b.id == 2 && b.name.empty() && b.age == 0);

    // Plugins must reject null, empty, or already-errored archives safely.
    serialize_iarchive null_ia(nullptr, 10);
    ASSERT((b << null_ia).error);
    nlohmann::json j;
    serialize_iarchive null_j(nullptr, 10);
    ASSERT((j << null_j).error);
    JsonType jt;
    serialize_iarchive null_jt(nullptr, 10);
    ASSERT((jt << null_jt).error);
    std::vector<msg::FbMsgT> fbs;
    std::vector<nlohmann::json> jsons;
    std::vector<JsonType> jts;
    ASSERT(!deserialize(std::string("\x01\x01", 2), fbs));
    ASSERT(!deserialize(std::string("\x01\x01", 2), jsons));
    ASSERT(!deserialize(std::string("\x01\x01", 2), jts));
  }
}

}  // namespace rpc_core_test
