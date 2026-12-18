/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime;

namespace Dokime.Templates;

public static class Expressions
{
  public static DataExpression Field(string stream, string field) => new() { Stream = new FieldReference { Identifier = stream, Field = field } };
  public static DataExpression At(this DataExpression input, string recordType) => new() { Label = input.Label, Transform = new TransformExpression { Input = input.Clone(), At = new AtExpression { RecordType = recordType } } };
  public static DataExpression WithinS(this DataExpression input, double toleranceS)
  {
    if (input.Transform?.KindCase != TransformExpression.KindOneofCase.At)
      throw new ArgumentException("Set Within Seconds: Apply At Before WithinS", nameof(input));
    var value = input.Clone();
    value.Transform.At.WithinS = toleranceS;
    return value;
  }
  public static DataExpression Detail(this DataExpression input, string name) => new() { Label = input.Label, Transform = new TransformExpression { Input = input.Clone(), Detail = name } };
  public static DataExpression Reduce(this DataExpression input, Aggregate kind) => new() { Label = input.Label, Aggregate = new AggregateExpression { Input = input.Clone(), Kind = kind } };
  public static DataExpression Count(this DataExpression input) => input.Reduce(Aggregate.Count);
  public static DataExpression Sum(this DataExpression input) => input.Reduce(Aggregate.Sum);
  public static DataExpression Min(this DataExpression input) => input.Reduce(Aggregate.Min);
  public static DataExpression Max(this DataExpression input) => input.Reduce(Aggregate.Max);
  public static DataExpression Mean(this DataExpression input) => input.Reduce(Aggregate.Mean);
  public static DataExpression Std(this DataExpression input) => input.Reduce(Aggregate.Stddev);
  public static DataExpression Median(this DataExpression input) => input.Reduce(Aggregate.Median);
  public static DataExpression Percentile(this DataExpression input, double rank) => new() { Label = input.Label, Aggregate = new AggregateExpression { Input = input.Clone(), Kind = Aggregate.Percentile, Percentile = rank } };
  public static DataExpression Rms(this DataExpression input) => input.Reduce(Aggregate.Rms);
  public static DataExpression First(this DataExpression input) => input.Reduce(Aggregate.First);
  public static DataExpression Last(this DataExpression input) => input.Reduce(Aggregate.Last);
}
