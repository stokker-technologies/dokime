/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

#include "harmos/harmos.hpp"
#include "harmos/plugin/v1/instance.grpc.pb.h"
#include <grpcpp/grpcpp.h>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

class PluginHost {
public:
  explicit PluginHost(const std::string &address)
      : stub_(harmos::plugin::v1::Instance::NewStub(grpc::CreateChannel(address, grpc::InsecureChannelCredentials()))) {}
  harmos::plugin::v1::InstanceGetResponse describe() {
    grpc::ClientContext context;
    harmos::plugin::v1::InstanceGetRequest request;
    request.set_revision(1);
    harmos::plugin::v1::InstanceGetResponse response;
    auto status = stub_->Get(&context, request, &response);
    if (!status.ok())
      throw harmos::TransportError(status.error_code(), status.error_message());
    return response;
  }
  std::function<std::string(const harmos::plugin::v1::ChildRequest &)> child;
  template <class R, class Q> R invoke(std::string operation, Q request, std::string scope = {}) {
    grpc::ClientContext context;
    auto call = stub_->Invoke(&context);
    harmos::plugin::v1::InstanceInvokeRequest frame;
    frame.mutable_request()->set_operation(std::move(operation));
    frame.mutable_request()->set_invocation(std::to_string(++invocation_));
    frame.mutable_request()->set_attempt(1);
    frame.mutable_request()->set_scope(std::move(scope));
    frame.mutable_request()->set_payload(harmos::plugin::detail::encode(request));
    call->Write(frame);
    harmos::plugin::v1::InstanceInvokeResponse output;
    std::string payload;
    while (call->Read(&output)) {
      if (output.has_child()) {
        if (!child) {
          context.TryCancel();
          call->WritesDone();
          call->Finish();
          throw std::invalid_argument("Answer Child Call: Register the Test Host Handler");
        }
        try {
          harmos::plugin::v1::InstanceInvokeRequest reply;
          reply.mutable_child()->set_call(output.child().call());
          reply.mutable_child()->set_payload(child(output.child()));
          call->Write(reply);
        } catch (...) {
          context.TryCancel();
          call->WritesDone();
          call->Finish();
          throw;
        }
      }
      if (output.has_response()) {
        call->WritesDone();
        if (output.response().has_failure()) {
          const auto failure = output.response().failure();
          call->Finish();
          throw harmos::OperationError(failure);
        }
        payload = output.response().payload();
      }
    }
    auto status = call->Finish();
    if (!status.ok())
      throw harmos::TransportError(status.error_code(), status.error_message());
    return harmos::plugin::decode<R>(payload);
  }
  // One Stream's Sampling Call: Demand Opens and Closes a Sampling Period, and Each Window Is Answered in Full.
  class Samples {
  public:
    Samples(PluginHost &host, const std::string &stream) : host_(host), stream_(stream), call_(host.stub_->Samples(&context_)) {
      Request request;
      request.mutable_open()->set_stream(stream);
      request.mutable_open()->set_scope("execution");
      call_->Write(request);
    }
    ~Samples() {
      if (ended_)
        return;
      context_.TryCancel();
      call_->Finish();
    }
    void demand(bool active) {
      Request request;
      request.mutable_demand();
      if (active)
        request.mutable_demand()->add_streams(stream_);
      call_->Write(request);
      if (!read().has_demand())
        throw std::runtime_error("Change Sampling Demand: Expected Its Acknowledgement");
    }
    // Answers Child Calls With the Host's Handler Until the Window's Last Part, Whose Columns or Failure It Returns.
    harmos::plugin::v1::SampleBatch window(std::uint64_t count) {
      grant(count);
      return answer().batch();
    }
    // Answers One Window of an Observer That Fills Several Streams, One Part per Sample.
    std::vector<harmos::plugin::v1::CollectionBatch> ticks(std::uint64_t count) {
      grant(count);
      std::vector<harmos::plugin::v1::CollectionBatch> result;
      while (result.size() < count)
        result.push_back(answer().collection());
      return result;
    }

  private:
    using Request = harmos::plugin::v1::InstanceSamplesRequest;
    using Response = harmos::plugin::v1::InstanceSamplesResponse;
    void grant(std::uint64_t count) {
      Request request;
      auto &window = *request.mutable_window();
      window.mutable_start()->set_seconds(1);
      window.mutable_period()->set_nanos(1000000);
      window.set_count(count);
      window.set_sequence(sequence_);
      sequence_ += count;
      call_->Write(request);
    }
    Response answer() {
      for (;;) {
        const auto response = read();
        if (response.has_batch() || response.has_collection())
          return response;
        if (response.has_child()) {
          Request reply;
          reply.mutable_child()->set_call(response.child().call());
          reply.mutable_child()->set_payload(host_.child(response.child()));
          call_->Write(reply);
        }
      }
    }
    Response read() {
      Response response;
      if (call_->Read(&response))
        return response;
      ended_ = true;
      const auto status = call_->Finish();
      throw harmos::TransportError(status.error_code(), status.error_message());
    }
    PluginHost &host_;
    std::string stream_;
    std::uint64_t sequence_ = 1;
    bool ended_ = false;
    grpc::ClientContext context_;
    std::unique_ptr<grpc::ClientReaderWriter<Request, Response>> call_;
  };
  void stop() {
    grpc::ClientContext context;
    harmos::plugin::v1::InstanceStopResponse response;
    auto status = stub_->Stop(&context, {}, &response);
    if (!status.ok())
      throw harmos::TransportError(status.error_code(), status.error_message());
  }

private:
  std::unique_ptr<harmos::plugin::v1::Instance::Stub> stub_;
  unsigned invocation_ = 0;
};

/* === Templates === */

/* === Public Declarations === */
