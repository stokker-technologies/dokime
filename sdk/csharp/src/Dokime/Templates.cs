/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

namespace Dokime.Templates;

/// <summary>One test: its parameters, the data it captures, and its <c>[Step]</c> and <c>[Criterion]</c> methods.</summary>
public abstract class TestTemplate
{
  public virtual string Identifier => Identifiers.Build(GetType().Name, type: true);
  public virtual string Label => AuthorNames.Label(GetType().Name, "TestTemplate");
  /// <summary>The observers it samples, each created here, as in <c>Observers => [new RailObserver()]</c>.</summary>
  public virtual IReadOnlyList<Observer> Observers => [];
  /// <summary>The records its steps write, as in <c>Records => [typeof(LoadPoint)]</c>; its observers' records need no mention.</summary>
  public virtual IReadOnlyList<RecordType> Records => [];
  /// <summary>Only the streams none of its own observers feeds.</summary>
  public virtual IReadOnlyList<StreamSource> Streams => [];
  public virtual Documents.Document? ExecutionDocument => null;
  public virtual Documents.Document? CycleDocument => null;
  /// <summary>What a case runs, from its parameters alone: it is called when the case is created and again when it runs.</summary>
  public virtual Case Materialize() => new();
  public virtual Task InitializeAsync(Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;
  public virtual Task CleanupAsync(Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;

  internal virtual System.Type? ParametersType => null;
  internal virtual void Load(TestCase testCase, bool execution)
  {
  }

  // Nested, So an Author's Template Reads These Names Before the Host's Own Case, Step and Criterion.

  /// <summary>What one case runs; a part left out stays as the template declares it.</summary>
  public sealed class Case
  {
    public IReadOnlyList<Step>? Steps
    {
      get; init;
    }
    public IReadOnlyList<Criterion>? Criteria
    {
      get; init;
    }
    public IReadOnlyList<StreamSource>? Streams
    {
      get; init;
    }
  }

  /// <summary>One run of a <c>[Step]</c> method, as in
  /// <c>new Step("Channel 2", Measure) { Identifier = "channel_2", Arguments = new() { ["channel"] = 2 } }</c>.</summary>
  public sealed class Step(string label, Delegate handler)
  {
    public string Label { get; } = label;
    public Delegate Handler { get; } = handler;
    /// <summary>Its name within the case; the method's own unless several steps run it.</summary>
    public string? Identifier
    {
      get; init;
    }
    /// <summary>What the method takes after its context, by parameter name.</summary>
    public Dictionary<string, object?> Arguments { get; init; } = [];
  }

  /// <summary>One evaluation of a <c>[Criterion]</c> method.</summary>
  public sealed class Criterion(string label, Delegate handler)
  {
    public string Label { get; } = label;
    public Delegate Handler { get; } = handler;
    /// <summary>Its name within the case; the method's own unless several criteria run it.</summary>
    public string? Identifier
    {
      get; init;
    }
    /// <summary>What the method takes after its context, by parameter name.</summary>
    public Dictionary<string, object?> Arguments { get; init; } = [];
  }
}

/// <summary>A test whose cases state <typeparamref name="TParameters"/>, read through <see cref="Parameters"/>.</summary>
public abstract class TestTemplate<TParameters> : TestTemplate where TParameters : Parameters
{
  private TParameters? parameters;
  /// <summary>What this case states.</summary>
  public TParameters Parameters => parameters
    ?? throw new InvalidOperationException("Read Parameters: Open Them in Materialize, a Step, a Criterion or a Lifecycle Method");
  internal override System.Type ParametersType => typeof(TParameters);
  internal override void Load(TestCase testCase, bool execution) => parameters = (TParameters)Templates.Parameters.Read(typeof(TParameters), testCase.Parameters, execution);
}
