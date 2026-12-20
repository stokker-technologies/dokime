// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf;
using Stories.Support;
using Xunit;
using Context = Dokime.Templates.Context;
using Environment = System.Environment;
using File = Dokime.Templates.File;
using IOFile = System.IO.File;

namespace Stories.Integration;

public sealed class FileParameters : IDisposable
{
  private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory, Guid.NewGuid().ToString())).FullName;
  private readonly string cache = OperatingSystem.IsWindows() ? "LOCALAPPDATA" : "XDG_CACHE_HOME";
  private readonly string? previousRoot = Environment.GetEnvironmentVariable("DOKIME_PLUGIN_ROOT");
  private readonly string? previousCache;

  public FileParameters()
  {
    previousCache = Environment.GetEnvironmentVariable(cache);
    Environment.SetEnvironmentVariable(cache, root);
    Environment.SetEnvironmentVariable("DOKIME_PLUGIN_ROOT", root);
    Directory.CreateDirectory(Path.Combine(root, "assets"));
  }

  public void Dispose()
  {
    Environment.SetEnvironmentVariable(cache, previousCache);
    Environment.SetEnvironmentVariable("DOKIME_PLUGIN_ROOT", previousRoot);
    foreach (var file in Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories))
      new FileInfo(file).IsReadOnly = false;
    Directory.Delete(root, true);
  }

  private sealed class ProjectPlugin : Dokime.Plugin
  {
    public override IReadOnlyList<Type> Suites => [typeof(ProjectSuite)];
  }

  private sealed class ProjectSuite : Suite
  {
    public override IReadOnlyList<Type> Templates => [typeof(ProjectTemplate)];
  }

  private sealed class ProjectTemplate : TestTemplate
  {
    public override IReadOnlyList<Parameter> Parameters =>
      [new FileParameter("project", "Project File") { Default = "assets/project.XML", MediaTypes = ["application/xml"] },
       new FileParameter("extra", "Optional Input") { Required = false }];

    public override TestCase Materialize(TestCase testCase)
    {
      Assert.Null(testCase.File("extra"));
      var project = testCase.File("project")!;
      Assert.Equal("project.XML", project.Name);
      Assert.Equal(64, project.Digest.Length);
      Assert.Contains("Execution Handler", Assert.Throws<InvalidOperationException>(() => project.Path).Message);
      return testCase;
    }

    [Step("Read Project")]
    public Task ReadProject(Context context)
    {
      Assert.Null(context.File("extra"));
      var file = Assert.IsType<File>(context.Parameters["project"]);
      Assert.Equal("<project/>", IOFile.ReadAllText(file.Path));
      Assert.True(new FileInfo(file.Path).IsReadOnly);
      return Task.CompletedTask;
    }
  }

  [Fact]
  public void MissingDefaultIsRefusedAtDescription()
  {
    var error = Assert.Throws<ArgumentException>(() => new ProjectPlugin().Describe());
    Assert.Contains("Parameter project", error.Message);
    Assert.Contains("assets/project.XML", error.Message);
    Assert.DoesNotContain(new ExamplePlugin().Describe().Operations, op => op.Identifier.EndsWith(".inputs.read"));
  }

  [Fact]
  public async Task ConcurrentDownloadsReuseOneReadOnlyCopy()
  {
    var data = ByteString.CopyFromUtf8("shared project");
    var digest = ByteString.CopyFrom(System.Security.Cryptography.SHA256.HashData(data.Span));
    var input = new FileValue
    {
      Name = "project.XML",
      Sha256 = digest,
      SizeBytes = (ulong)data.Length,
      File = new Harmos.FileReference { Sha256 = digest, Length = (ulong)data.Length }
    };
    var ready = new TaskCompletionSource<ByteString>(TaskCreationOptions.RunContinuationsAsynchronously);
    var first = Inputs.DownloadAsync(input, _ => ready.Task);
    var second = Inputs.DownloadAsync(input, _ => ready.Task);
    ready.SetResult(data);
    await Task.WhenAll(first, second);
    var path = Inputs.Cache(input);
    Assert.True(new FileInfo(path).IsReadOnly);
    Assert.Single(Directory.GetFiles(Path.GetDirectoryName(path)!));
    Assert.Equal(data.ToByteArray(), await IOFile.ReadAllBytesAsync(path));
  }

  [Fact]
  public async Task AuthorReadsVerifiedInputsAndClientSelectsAnUpload()
  {
    var bytes = ByteString.CopyFromUtf8("<project/>");
    await IOFile.WriteAllBytesAsync(Path.Combine(root, "assets", "project.XML"), bytes.ToByteArray());
    await using var server = await PluginServer.StartAsync(new ProjectPlugin());
    var description = await server.Wire.DescribeAsync();
    ByteString Section(string type) => description.Declarations.Sections.Single(item => item.Type == type).Payload;
    var read = FilesContribution.Parser.ParseFrom(Section(FilesContribution.Descriptor.FullName)).Read;
    Assert.Equal(Harmos.Visibility.Protected, description.Declarations.Operations.Single(item => item.Id == read).Visibility);
    var template = Suites.Parser.ParseFrom(Section(Suites.Descriptor.FullName)).Suites_[0].Templates[0];
    var parameter = template.Parameters[0];
    Assert.True(parameter.Required);
    Assert.False(template.Parameters[1].Required);
    Assert.Equal("application/xml", parameter.Expression.Literal.File.MediaType);
    Assert.Equal("application/xml", Assert.Single(parameter.MediaTypes));
    var input = parameter.Expression.Literal.File;
    Assert.Null(input.File);
    var chunk = await server.Wire.InvokeAsync<FilesReadResponse>(description, read,
      new FilesReadRequest { Sha256 = input.Sha256, Offset = 1, MaxBytes = 7 });
    Assert.Equal("project", chunk.Data.ToStringUtf8());

    input.File = new Harmos.FileReference { Sha256 = input.Sha256, Length = input.SizeBytes };
    input.Source = FileSource.Uploaded;
    Assert.Equal(input.File, Scalars.Encode(File.Uploaded(input.Name, input.File)).File.File);
    var request = new TestCasesMaterializeRequest { Template = template.Metadata.Identifier };
    request.Parameters.Add("project", parameter.Expression.Literal);
    var testCase = (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, template.Materialize, request)).TestCase;
    Assert.Equal(input, testCase.Parameters["project"].File);

    var path = Inputs.Cache(input);
    await Assert.ThrowsAsync<InvalidDataException>(() => Inputs.DownloadAsync(input, _ => Task.FromResult(ByteString.CopyFromUtf8("!project/>"))));
    Assert.False(IOFile.Exists(path));
    await IOFile.WriteAllTextAsync(path, "!project/>");
    new FileInfo(path).IsReadOnly = true;
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = template.Metadata.Identifier, TestCase = testCase } };
    var step = testCase.Steps[0];
    await server.Wire.InvokeAsync<StepsExecuteResponse>(description, step.Operation,
      new StepsExecuteRequest { Execution = "inputs", Step = step.Metadata.Identifier, TestCase = testCase, Origin = origin }, "inputs", child =>
      {
        Assert.Equal(HostContracts.FilesRead.Contract.Id, child.Operation);
        return new Dokime.Clients.FilesReadResponse { Data = bytes }.ToByteString();
      });
    await Inputs.DownloadAsync(input, _ => throw new InvalidOperationException("Verified Copy Should Be Reused"));
    Assert.Single(Directory.GetFiles(Path.GetDirectoryName(path)!));
  }
}
