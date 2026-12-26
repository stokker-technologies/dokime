/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/rows.hpp"
#include <algorithm>
#include <google/protobuf/dynamic_message.h>
#include <set>

using google::protobuf::Descriptor;
using google::protobuf::DescriptorPool;
using google::protobuf::DynamicMessageFactory;
using google::protobuf::FieldDescriptorProto;
using google::protobuf::FileDescriptorProto;
using google::protobuf::Message;
using std::invalid_argument;
using std::move;
using std::set;
using std::string;
using std::unique_ptr;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::templates::detail {
void list_every_member(const string &name, size_t members, size_t listed) {
  if (members > listed)
    throw invalid_argument("Declare " + name + ": List Every Member in Its definition(); It Has " + std::to_string(members) +
                           " and Lists " + std::to_string(listed));
}

RowShape::RowShape(string type, Row declaration, size_t members, void (*declare)(harmos::plugin::Registrar &))
    : name(move(type)), label(declaration.label.empty() ? build_label(name) : move(declaration.label)),
      identifier(build_identifier(name, move(declaration.identifier))), fields_(move(declaration.fields)), declare_(declare) {
  FileDescriptorProto file;
  auto folder = declaration.package;
  std::replace(folder.begin(), folder.end(), '.', '/');
  file.set_name(folder + "/" + name + ".proto");
  file.set_package(declaration.package);
  file.set_syntax("proto3");
  auto *message = file.add_message_type();
  message->set_name(name);
  set<string> names;
  list_every_member(name, members, fields_.size());
  for (const auto &field : fields_) {
    const auto &member = field.contract_.identifier();
    if (field.contract_.label().find_first_not_of(" \t\r\n") == string::npos)
      throw invalid_argument("Declare " + name + ": Label " + member);
    if (!names.insert(member).second)
      throw invalid_argument("Declare " + name + ": List " + member + " Once");
    auto *wire = message->add_field();
    *wire = field.wire_;
    wire->set_name(member);
    wire->set_number(message->field_size());
    // The Wire Format Reads a Map as Repeated Entries of a Message Named After Its Field.
    if (wire->type() == FieldDescriptorProto::TYPE_MESSAGE) {
      auto *entry = message->add_nested_type();
      for (bool upper = true; const char letter : member) {
        if (letter != '_')
          entry->mutable_name()->push_back(upper && letter >= 'a' && letter <= 'z' ? static_cast<char>(letter - 'a' + 'A') : letter);
        upper = letter == '_';
      }
      entry->mutable_name()->append("Entry");
      entry->mutable_options()->set_map_entry(true);
      for (const auto *part : {"key", "value"}) {
        auto *text = entry->add_field();
        text->set_name(part);
        text->set_number(entry->field_size());
        text->set_type(FieldDescriptorProto::TYPE_STRING);
        text->set_label(FieldDescriptorProto::LABEL_OPTIONAL);
      }
      wire->set_type_name(entry->name());
    }
    if (!wire->proto3_optional())
      continue;
    wire->set_oneof_index(message->oneof_decl_size());
    message->add_oneof_decl()->set_name("_" + member);
  }
  auto *columns = file.add_message_type();
  *columns = *message;
  columns->set_name(name + "Columns");
  columns->clear_oneof_decl();
  for (auto &wire : *columns->mutable_field()) {
    // An Optional Value Repeats a Message of Its Own, Which a Row Without It Leaves Empty.
    if (wire.proto3_optional()) {
      auto *holder = columns->add_nested_type();
      holder->set_name("Field" + std::to_string(wire.number()));
      auto *value = holder->add_field();
      *value = wire;
      value->set_name("value");
      value->set_number(1);
      value->set_oneof_index(0);
      holder->add_oneof_decl()->set_name("_value");
      wire.set_type(FieldDescriptorProto::TYPE_MESSAGE);
      wire.set_type_name(holder->name());
    }
    wire.set_label(FieldDescriptorProto::LABEL_REPEATED);
    wire.clear_oneof_index();
    wire.clear_proto3_optional();
  }
  auto *pool = new DescriptorPool;
  auto *factory = new DynamicMessageFactory;
  const auto *built = pool->BuildFile(file);
  if (!built)
    throw invalid_argument("Declare " + name + ": Use a Valid Package and Distinct Member Names");
  row = built->message_type(0);
  row_ = factory->GetPrototype(row);
  columns_ = factory->GetPrototype(built->message_type(1));
}

void RowShape::contracts(google::protobuf::RepeatedPtrField<dokime::detail::payloads::FieldContract> &target) const {
  for (const auto &field : fields_)
    *target.Add() = field.contract_;
}

void RowShape::declare(harmos::plugin::Registrar &registrar) const {
  declare_(registrar);
}

unique_ptr<Message> RowShape::message(const void *value) const {
  unique_ptr<Message> result(row_->New());
  for (int index = 0; index < row->field_count(); ++index)
    fields_[static_cast<std::size_t>(index)].write_(value, *result, row->field(index));
  return result;
}

unique_ptr<Message> RowShape::columns() const {
  return unique_ptr<Message>(columns_->New());
}

void RowShape::append(Message &columns, const void *value) const {
  const auto *descriptor = columns.GetDescriptor();
  for (int index = 0; index < descriptor->field_count(); ++index) {
    const auto *field = descriptor->field(index);
    auto *holder = field->message_type() ? columns.GetReflection()->AddMessage(&columns, field) : &columns;
    fields_[static_cast<std::size_t>(index)].write_(value, *holder, field->message_type() ? field->message_type()->field(0) : field);
  }
}

void RowShape::read(const string &payload, void *value) const {
  const unique_ptr<Message> message(row_->New());
  if (!message->ParseFromString(payload))
    throw invalid_argument("Read " + name + ": Select Rows Stored With This Declaration");
  for (int index = 0; index < row->field_count(); ++index)
    fields_[static_cast<std::size_t>(index)].read_(value, *message, row->field(index));
}
} // namespace dokime::templates::detail

/* === Private Functions === */

/* === Entry Point === */
