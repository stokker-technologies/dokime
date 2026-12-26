// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Clients.EvidenceResources;
using Dokime.Plugins;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Stories.Support;
using Xunit;

namespace Stories.Integration;

public sealed class AuthorRunsAMeasurement
{
  [Fact]
  public async Task CapturePromptRecordReadCriterionAndDispose()
  {
    var plugin = new ExamplePlugin();
    await using var server = await PluginServer.StartAsync(plugin);
    var description = await server.Wire.DescribeAsync();
    var catalog = Suites.Parser.ParseFrom(description.Declarations.Sections.Single(item => item.Type == Suites.Descriptor.FullName).Payload);
    var template = Assert.Single(Assert.Single(catalog.Suites_).Templates);
    var testCase = (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, template.Materialize,
      new TestCasesMaterializeRequest { Template = template.Metadata.Identifier })).TestCase;
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = template.Metadata.Identifier, TestCase = testCase } };
    RecordsAppendRequest? stored = null;
    await server.Wire.InvokeAsync<StepsExecuteResponse>(description, testCase.Steps[0].Operation,
      new StepsExecuteRequest { Execution = "capture-run", Step = testCase.Steps[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "capture-run", child =>
      {
        if (child.Operation == "harmos.plugin.v1.Time/Get")
          return new Harmos.Clients.TimeGetResponse { Now = new Timestamp { Seconds = 120 } }.ToByteString();
        if (child.Operation == HostContracts.PromptsCreate.Contract.Id)
        {
          var request = Dokime.Clients.PromptsCreateRequest.Parser.ParseFrom(child.Payload);
          if (request.Definition.Fields.Count == 0)
          {
            Assert.Equal("example.capture.confirmation.question", request.Prompt);
            return new Dokime.Clients.PromptsCreateResponse { Accepted = true, Choice = request.Definition.Choices[0] }.ToByteString();
          }
          Assert.Equal("example.capture.confirmation.inspection", request.Prompt);
          Assert.Equal("Look at the Indicator", request.Definition.Message);
          Assert.Equal([(true, "Steady"), (true, null), (true, "false")],
            request.Definition.Fields.Select(field => (field.Required, field.Expression?.Literal is { } value ? value.HasText ? value.Text : "false" : null)));
          var submitted = new Dokime.Clients.PromptsCreateResponse { Accepted = true };
          submitted.Values.Add("note", request.Definition.Fields[0].Expression.Literal);
          submitted.Values.Add("supply", new Dokime.Value { Number = 12.5 });
          submitted.Values.Add("passed", new Dokime.Value { Boolean = true });
          return submitted.ToByteString();
        }
        Assert.Equal(HostContracts.EvidenceRecordsAppend.Contract.Id, child.Operation);
        stored = RecordsAppendRequest.Parser.ParseFrom(child.Payload);
        return new RecordsAppendResponse { Ordinal = 1 }.ToByteString();
      });
    Assert.Equal("example.confirmation", stored!.Kind);
    Assert.True(Payload<Confirmation>.Unpack(stored.Payload).Accepted);
    var outcome = await server.Wire.InvokeAsync<CriteriaEvaluateResponse>(description, testCase.Criteria[0].Operation,
      new CriteriaEvaluateRequest { Execution = "capture-run", Criterion = testCase.Criteria[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "capture-run", child =>
      {
        var request = RecordsListRequest.Parser.ParseFrom(child.Payload);
        Assert.Equal("example.capture.confirmation.confirm", request.Selection.Scope.StepId);
        return new RecordsListResponse { Last = new CapturedRecord { Payload = stored.Payload } }.ToByteString();
      });
    Assert.True(outcome.Passed);
    await server.Wire.InvokeAsync<ExecutionsCleanupResponse>(description, template.Cleanup,
      new ExecutionsCleanupRequest { Execution = "capture-run", TestCase = testCase, Origin = origin, Termination = Termination.Completed }, "capture-run");
    var cancelled = await Assert.ThrowsAsync<Harmos.OperationException>(() => server.Wire.InvokeAsync<StepsExecuteResponse>(description, testCase.Steps[0].Operation,
      new StepsExecuteRequest { Execution = "cancelled-run", Step = testCase.Steps[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "cancelled-run",
      _ => new Dokime.Clients.PromptsCreateResponse().ToByteString()));
    Assert.Contains("Prompt Continue?: The Operator Cancelled It", cancelled.Message);
    Assert.Equal("prompt_cancelled", cancelled.Code);
    Assert.Equal(2, plugin.Reads);
    Assert.Equal(1, plugin.Cleanups);
    Assert.Equal(1, plugin.Disposals);
  }
}
