// SPDX-License-Identifier: Apache-2.0

using System.Numerics;
using System.Globalization;
using Dokime.Clients.EvidenceResources;
using Google.Protobuf.WellKnownTypes;

namespace Dokime;

public sealed record Rational(BigInteger Numerator, BigInteger Denominator)
{
  internal ExactNumber ToWire()
  {
    if (Denominator.IsZero)
      throw new ArgumentException("Encode Rational: Supply a Nonzero Denominator");
    var divisor = BigInteger.GreatestCommonDivisor(Numerator, Denominator);
    return new ExactNumber
    {
      Negative = Numerator.Sign * Denominator.Sign < 0,
      Numerator = BigInteger.Abs(Numerator / divisor).ToString(CultureInfo.InvariantCulture),
      Denominator = BigInteger.Abs(Denominator / divisor).ToString(CultureInfo.InvariantCulture)
    };
  }
}
/// <summary>One field's values summarized; what the field itself holds keeps its type, so a whole number stays exact.</summary>
/// <remarks><c>Median</c> and the percentiles are exact when a step is named; over a whole run that is still open they are
/// estimates within one histogram bin.</remarks>
public sealed record Statistics<T>(ulong Count, T Min, T Max, T First, T Last, double Mean, double Stddev, double Median, double P05, double P95,
  double P99) where T : struct, INumber<T>
{
  private readonly Value sum = new();

  internal TTotal Total<TTotal>() where TTotal : struct, INumber<TTotal> => Number<TTotal>(sum);

  internal Statistics(Clients.Statistics value) : this(value.Count, Number<T>(value.Min), Number<T>(value.Max), Number<T>(value.First),
    Number<T>(value.Last), Number<double>(value.Mean), value.Stddev, Number<double>(value.Median), Number<double>(value.P05),
    Number<double>(value.P95), Number<double>(value.P99)) => sum = value.Sum;

  private static TNumber Number<TNumber>(Value value) where TNumber : struct, INumber<TNumber>
  {
    switch (value.KindCase)
    {
      case Value.KindOneofCase.Number:
        return TNumber.CreateChecked(value.Number);
      case Value.KindOneofCase.Integer:
        return TNumber.CreateChecked(value.Integer);
      case Value.KindOneofCase.UnsignedInteger:
        return TNumber.CreateChecked(value.UnsignedInteger);
      case Value.KindOneofCase.Exact:
        var numerator = BigInteger.Parse(value.Exact.Numerator, CultureInfo.InvariantCulture) * (value.Exact.Negative ? -1 : 1);
        var denominator = BigInteger.Parse(value.Exact.Denominator, CultureInfo.InvariantCulture);
        return denominator.IsOne ? TNumber.CreateChecked(numerator) : TNumber.CreateChecked((double)numerator / (double)denominator);
      default:
        throw new InvalidOperationException("Read Statistics: Missing Payload");
    }
  }
}

public sealed record RecordRow<T>(string Identifier, ulong Sequence, long TimestampNs, long ReceivedAtNs, string RecordType,
  uint SchemaVersion, string Source, T Value);
public sealed record SampleRow<T>(string Identifier, ulong Sequence, long TimestampNs, long ReceivedAtNs, string Stream,
  uint SchemaVersion, string Source, T Value, IReadOnlyDictionary<string, object?> Values);

internal static class EvidenceSelection
{
  internal static CapturedRecordSelection Of(string step, string? execution = null)
  {
    var scope = new EvidenceScope();
    if (execution is not null)
      scope.ExecutionId = execution;
    if (step.Length > 0)
      scope.StepId = step;
    return new CapturedRecordSelection { Scope = scope };
  }
}

internal static class EvidenceTime
{
  internal static long Nanoseconds(Timestamp value) => checked(value.Seconds * 1_000_000_000 + value.Nanos);
}
