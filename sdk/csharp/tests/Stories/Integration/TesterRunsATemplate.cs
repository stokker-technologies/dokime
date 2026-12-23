// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Testing;
using Stories.Support;
using Xunit;

namespace Stories.Integration;

[Trait("Layer", "Host")]
public sealed class TesterRunsATemplate : IDisposable
{
  private readonly DirectoryInfo temporary = Directory.CreateTempSubdirectory();
  private readonly Dictionary<string, string?> replaced = [];

  public TesterRunsATemplate()
  {
    // The Command Comes From PATH, and Its Folders Land Where This Test Can See Them.
    Replace("PATH", Path.GetDirectoryName(ReferenceHost.Artifact("DOKIME_TEST_CLI")) + Path.PathSeparator + Environment.GetEnvironmentVariable("PATH"));
    foreach (var name in new[] { "TMP", "TEMP", "TMPDIR" })
      Replace(name, temporary.FullName);
  }

  [Fact]
  public async Task OneCallRunsATemplateOnAThrowawayHost()
  {
    await using (var host = await TestHost.StartAsync())
    {
      var client = host.Client;
      await client.Plugins.RegisterAsync(new ExamplePlugin());

      // A Field Left Out Keeps What the Step Prefilled, Here the Note the Record Asks For.
      var seen = new PromptAnswer(Values: new Dictionary<string, object?> { ["supply"] = 12.5, ["passed"] = true });
      var run = await client.RunAsync<ConfirmationTestTemplate>(answers: new Answers { ["Continue?"] = "Yes", ["Look at the Indicator"] = seen });
      Assert.True((await run.Records<Confirmation>().LastAsync()).Accepted);

      // A Function Answers Every Case.
      var dark = new PromptAnswer(Values: new Dictionary<string, object?> { ["note"] = "Dark", ["supply"] = 12.5, ["passed"] = true });
      var runs = await client.RunAllAsync<ConfirmationTestTemplate>(answers: new Answers(question =>
        Task.FromResult<PromptAnswer>(question.Fields.Count == 0 ? "Yes" : dark)));
      Assert.False((await Assert.Single(runs).Records<Confirmation>().LastAsync()).Accepted);

      // A Prompt Without an Answer Ends the Run, and an Answer Without a Prompt Is Not Silent.
      var missing = await Assert.ThrowsAsync<ArgumentException>(() => client.RunAsync<ConfirmationTestTemplate>(answers: new Answers { ["Continue?"] = "Yes" }));
      Assert.Contains("Answer Prompt Look at the Indicator", missing.Message);
      var unasked = await Assert.ThrowsAsync<ArgumentException>(() => client.RunAsync<ConfirmationTestTemplate>(
        answers: new Answers { ["Continue?"] = "Yes", ["Look at the Indicator"] = seen, ["Look at the Lamp"] = "Yes" }));
      Assert.Contains("No Prompt Asked Look at the Lamp", unasked.Message);
    }
    Assert.Empty(temporary.GetDirectories("dokime-throwaway-*"));
  }

  public void Dispose()
  {
    foreach (var (name, value) in replaced)
      Environment.SetEnvironmentVariable(name, value);
    temporary.Delete(recursive: true);
  }

  private void Replace(string name, string value)
  {
    replaced[name] = Environment.GetEnvironmentVariable(name);
    Environment.SetEnvironmentVariable(name, value);
  }
}
