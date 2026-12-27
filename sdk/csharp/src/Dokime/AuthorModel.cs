/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Reflection;
using System.Text.RegularExpressions;
using Dokime.Templates;

namespace Dokime;

public sealed class Lane
{
  private Lane(string name, Harmos.Plugins.Lane native)
  {
    Name = name;
    Native = native;
  }
  public string Name
  {
    get;
  }
  internal Harmos.Plugins.Lane Native
  {
    get;
  }
  public static Lane Serial(string name) => new(name, Harmos.Plugins.Lane.Serial(name));
  public static Lane Concurrent(string name, uint width) => new(name, Harmos.Plugins.Lane.Concurrent(name, width));
  public static Lane Unbounded(string name) => new(name, Harmos.Plugins.Lane.Unbounded(name));
}

public abstract class Plugin
{
  private Plugins.Plugin? adapter;
  public virtual string Identifier => Identifiers.Build(GetType().Name, type: true);
  public virtual string Label => AuthorNames.Label(GetType().Name, "Plugin");
  public virtual string Description => "";
  public virtual IReadOnlyList<string> Tags => [];
  public virtual IReadOnlyDictionary<string, object?> Attributes => new Dictionary<string, object?>();
  public virtual string Version => GetType().Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0]
    ?? throw new ArgumentException("Describe Plugin: Set the Plugin Project Version");
  public virtual Task InitializeAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;
  public virtual Task<IReadOnlyList<Dokime.Operations.TraceabilityEntry>> TraceabilityAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult<IReadOnlyList<Dokime.Operations.TraceabilityEntry>>([]);
  public virtual Task FinalizeAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;
  public virtual Func<Exception, Harmos.OperationException?>? Failure => null;
  public virtual IReadOnlyList<Type> Suites => [];
  public virtual IReadOnlyList<Delegate> Operations => [];
  public virtual IReadOnlyList<Type> Settings => [];
  public virtual IReadOnlyList<Type> Resources => [];
  public virtual IReadOnlyList<Dokime.Operations.Secret> Secrets => [];
  public virtual IReadOnlyList<Lane> Lanes => [];

  internal Plugins.Plugin Adapter
  {
    get
    {
      if (adapter is not null)
        return adapter;
      var identifier = Identifier;
      var suites = new List<Plugins.SuiteBinding>();
      foreach (var type in Suites)
      {
        if (Activator.CreateInstance(type) is not Suite suite)
          throw new ArgumentException("Describe Plugin: Declare Suite Classes");
        var identity = Identifiers.Build("", suite.Identifier, identifier);
        var templates = new List<Template>();
        foreach (var template in suite.Templates)
        {
          if (!typeof(TestTemplate).IsAssignableFrom(template))
            throw new ArgumentException("Describe Suite: Declare TestTemplate Classes");
          templates.Add(new Template(template, identity, identifier));
        }
        suites.Add(new Plugins.SuiteBinding(new Metadata { Identifier = identity, Label = suite.Label }, templates));
      }
      var value = new Plugins.Plugin(this, identifier, Version, suites.ToArray());
      foreach (var lane in Lanes)
        value.Lane(lane);
      foreach (var setting in Settings)
        value.Setting(setting);
      foreach (var secret in Secrets)
        value.Secret(secret);
      foreach (var handler in Operations)
        Dokime.Operations.OperationRegistration.Register(value, handler, Lanes);
      adapter = value;
      return value;
    }
  }

  public PluginDescription Describe()
  {
    var declarations = Adapter.Build().Declarations();
    return new PluginDescription(Identifier, Label, Version,
      Adapter.Suites.Select(suite => new SuiteDescription(suite.Metadata.Identifier, suite.Metadata.Label,
        suite.Templates.Select(template => new TemplateDescription(template.Definition.Metadata.Identifier,
          template.Definition.Metadata.Label, template.Steps.Select(step => step.Identifier).ToArray(),
          template.Criteria.Select(criterion => criterion.Identifier).ToArray(), template.Observers.SelectMany(observer => observer.Written).Concat(template.Records).Select(record => Adapter.Names.Records[record.Identifier]).Distinct().ToArray())).ToArray())).ToArray(),
      declarations.Operations.Select(operation => new OperationDescription(operation.Id, operation.Lane)).ToArray(),
      declarations.Lanes.Select(lane => new LaneDescription(lane.Name, lane.Serial,
        lane.CapacityCase == Harmos.LaneDeclaration.CapacityOneofCase.Concurrent ? lane.Concurrent : null, lane.Unbounded)).ToArray());
  }

  // A Managed Launch Serves the Host; Otherwise DOKIME_REMOTE Selects Self-Registration, and Without It the Plugin Serves.
  public async Task RunAsync(CancellationToken cancellationToken = default)
  {
    if (System.Environment.GetEnvironmentVariable("HARMOS_HOST_ENDPOINT") is not null || System.Environment.GetEnvironmentVariable("HARMOS_LAUNCH_TOKEN") is not null)
    {
      await Adapter.Build().RunAsync(cancellationToken: cancellationToken);
      return;
    }
    var values = Configuration.Load();
    var remote = System.Environment.GetEnvironmentVariable("DOKIME_REMOTE") ?? values.GetValueOrDefault("DOKIME_REMOTE", "");
    if (remote.Length == 0)
    {
      await Adapter.Build().RunAsync(remote: true, cancellationToken: cancellationToken);
      return;
    }
    await using var client = await Client.ConnectAsync(new ConnectionSettings { Remote = remote }, cancellationToken);
    var registered = await client.Plugins.RegisterAsync(this, cancellationToken: cancellationToken);
    try
    {
      await registered.WaitAsync(cancellationToken);
    }
    catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
    {
    }
  }

}

public abstract class Suite
{
  /// <summary>Stored under the plugin's identifier, which it may leave out.</summary>
  public virtual string Identifier => Identifiers.Build(GetType().Name, type: true);
  public virtual string Label => AuthorNames.Label(GetType().Name, "Suite");
  public abstract IReadOnlyList<Type> Templates
  {
    get;
  }
}

public sealed record PluginDescription(string Identifier, string Label, string Version, IReadOnlyList<SuiteDescription> Suites,
  IReadOnlyList<OperationDescription> Operations, IReadOnlyList<LaneDescription> Lanes);
public sealed record OperationDescription(string Identifier, string Lane);
public sealed record LaneDescription(string Name, bool Serial, uint? Concurrent, bool Unbounded);
public sealed record SuiteDescription(string Identifier, string Label, IReadOnlyList<TemplateDescription> Templates);
public sealed record TemplateDescription(string Identifier, string Label, IReadOnlyList<string> Steps,
  IReadOnlyList<string> Criteria, IReadOnlyList<string> Records);

internal static class AuthorNames
{
  internal static string Label(string name, string suffix)
  {
    var stem = name.EndsWith(suffix, StringComparison.Ordinal) ? name[..^suffix.Length] : name;
    var words = Regex.Replace(Regex.Replace(stem, "([A-Z]+)([A-Z][a-z])", "$1 $2"), "([a-z0-9])([A-Z])", "$1 $2").Replace('_', ' ')
      .Split(' ', StringSplitOptions.RemoveEmptyEntries);
    var minor = new HashSet<string>(["a", "an", "the", "and", "but", "or", "nor", "as", "at", "by", "for", "in", "of", "on", "per", "to", "via"]);
    return string.Join(' ', words.Select((word, index) => word.All(char.IsUpper) ? word
      : index > 0 && index < words.Length - 1 && minor.Contains(word.ToLowerInvariant()) ? word.ToLowerInvariant()
      : char.ToUpperInvariant(word[0]) + word[1..].ToLowerInvariant()));
  }
}
