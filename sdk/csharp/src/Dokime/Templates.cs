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
  public virtual TestCase Materialize(TestCase testCase) => testCase;
  public virtual Task InitializeAsync(Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;
  public virtual Task CleanupAsync(Context context, CancellationToken cancellationToken = default) => Task.CompletedTask;

  internal virtual System.Type? ParametersType => null;
  internal virtual void Load(TestCase testCase, bool execution)
  {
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
  internal override void Load(TestCase testCase, bool execution) => parameters = (TParameters)Templates.Parameters.Read(typeof(TParameters), testCase, execution);
}
