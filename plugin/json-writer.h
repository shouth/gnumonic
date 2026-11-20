// SPDX-License-Identifier: Apache-2.0
//
// Minimal streaming JSON writer used by the plugin (C++11). It has no
// dependencies so that it can be included before the GCC headers.

#pragma once

#include <cinttypes>
#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>

namespace gnumonic {

class JsonWriter
{
public:
  const std::string &str() const { return out_; }

  JsonWriter &begin_object()
  {
    value_prefix();
    out_ += '{';
    first_.push_back(true);
    return *this;
  }

  JsonWriter &end_object()
  {
    out_ += '}';
    first_.pop_back();
    return *this;
  }

  JsonWriter &begin_array()
  {
    value_prefix();
    out_ += '[';
    first_.push_back(true);
    return *this;
  }

  JsonWriter &end_array()
  {
    out_ += ']';
    first_.pop_back();
    return *this;
  }

  JsonWriter &key(const char *k)
  {
    separator();
    write_string(k);
    out_ += ':';
    after_key_ = true;
    return *this;
  }

  JsonWriter &value(const char *s)
  {
    value_prefix();
    if (s) {
      write_string(s);
    } else {
      out_ += "null";
    }
    return *this;
  }

  JsonWriter &value(const std::string &s) { return value(s.c_str()); }

  JsonWriter &value(bool b)
  {
    value_prefix();
    out_ += b ? "true" : "false";
    return *this;
  }

  JsonWriter &value(std::uint64_t n)
  {
    value_prefix();
    char buf[32];
    std::snprintf(buf, sizeof buf, "%" PRIu64, n);
    out_ += buf;
    return *this;
  }

  JsonWriter &value(std::int64_t n)
  {
    value_prefix();
    char buf[32];
    std::snprintf(buf, sizeof buf, "%" PRId64, n);
    out_ += buf;
    return *this;
  }

  JsonWriter &value(int n) { return value(static_cast<std::int64_t>(n)); }
  JsonWriter &value(unsigned n) { return value(static_cast<std::uint64_t>(n)); }

  JsonWriter &null()
  {
    value_prefix();
    out_ += "null";
    return *this;
  }

  // Insert already-serialized JSON (e.g. GCC's own timevar report).
  JsonWriter &raw(const std::string &json)
  {
    value_prefix();
    out_ += json;
    return *this;
  }

  template <typename T>
  JsonWriter &field(const char *k, const T &v)
  {
    key(k);
    return value(v);
  }

private:
  std::string out_;
  std::vector<bool> first_;
  bool after_key_ = false;

  void separator()
  {
    if (!first_.empty()) {
      if (!first_.back()) {
        out_ += ',';
      }
      first_.back() = false;
    }
  }

  void value_prefix()
  {
    if (after_key_) {
      after_key_ = false;
    } else {
      separator();
    }
  }

  void write_string(const char *s)
  {
    out_ += '"';
    for (; *s; ++s) {
      unsigned char c = static_cast<unsigned char>(*s);
      switch (c) {
      case '"':
        out_ += "\\\"";
        break;
      case '\\':
        out_ += "\\\\";
        break;
      case '\n':
        out_ += "\\n";
        break;
      case '\r':
        out_ += "\\r";
        break;
      case '\t':
        out_ += "\\t";
        break;
      default:
        if (c < 0x20) {
          char buf[8];
          std::snprintf(buf, sizeof buf, "\\u%04x", c);
          out_ += buf;
        } else {
          out_ += static_cast<char>(c);
        }
      }
    }
    out_ += '"';
  }
};

} // namespace gnumonic
