/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Templates;

namespace Dokime.Documents;

/// <summary>Keeps the rows a comparison holds for; write one by comparing an expression, as in <c>Rail.Field(row => row.Voltage) > 12</c>.</summary>
public sealed class Filter
{
  internal Filter(DocumentFilter message) => Message = message;
  internal DocumentFilter Message
  {
    get;
  }
}

/// <summary>A value read from each row, or computed from several; comparing it builds a <see cref="Filter"/>.</summary>
/// <remarks>Arithmetic combines expressions row by row; an aggregate operand is one value over the whole run, so
/// <c>voltage - voltage.Median()</c> plots each sample's deviation from the run's median.</remarks>
public class Expression
{
  internal Expression(DataExpression message, string title = "")
  {
    Message = message;
    Title = title;
  }
  internal DataExpression Message
  {
    get;
  }
  // The Declared Field Label, Which Names a Plot That States None; the Host Reads Labels From the Frozen Declaration.
  internal string Title
  {
    get;
  }

  /// <summary>A field of a stream named at run time; read a declared stream's field from its class, as in <c>Rail.Field(row => row.Voltage)</c>.</summary>
  public static Expression Field(string stream, string field) => new(new() { Stream = new FieldReference { Identifier = stream, Field = field } });

  /// <summary>The value a case gives a parameter, by the parameter's identifier.</summary>
  public static Expression Parameter(string identifier) => new(new() { Parameter = identifier });

  /// <summary>A number is a literal operand.</summary>
  public static implicit operator Expression(double number) => new(new() { Literal = new Value { Number = number } });

  /// <summary>This value under its own label, which wins over the declared one.</summary>
  public Expression Label(string label)
  {
    var message = Message.Clone();
    message.Label = label;
    return new(message, label);
  }

  /// <summary>The value held when each record was written; <paramref name="within"/> leaves out one older than that.</summary>
  public Expression At(RecordName record, TimeSpan? within = null)
  {
    var at = new AtExpression { RecordType = record.Identifier };
    if (within is { } tolerance)
      at.WithinS = tolerance >= TimeSpan.Zero ? tolerance.TotalSeconds
        : throw new ArgumentException("Read Held Value: Set within to Zero or More Seconds");
    return Transform(new()
    {
      At = at
    });
  }
  public Expression Detail(string name) => Transform(new() { Detail = name });

  public Expression Count() => Reduce(Aggregate.Count);
  public Expression Sum() => Reduce(Aggregate.Sum);
  public Expression Min() => Reduce(Aggregate.Min);
  public Expression Max() => Reduce(Aggregate.Max);
  public Expression Mean() => Reduce(Aggregate.Mean);
  public Expression Std() => Reduce(Aggregate.Stddev);
  public Expression Median() => Reduce(Aggregate.Median);
  public Expression Percentile(double rank) => Reduce(Aggregate.Percentile, rank);
  public Expression Rms() => Reduce(Aggregate.Rms);
  public Expression First() => Reduce(Aggregate.First);
  public Expression Last() => Reduce(Aggregate.Last);

  public static Expression operator +(Expression left, Expression right) => Combine(left, ArithmeticOperator.Add, right);
  public static Expression operator -(Expression left, Expression right) => Combine(left, ArithmeticOperator.Subtract, right);
  public static Expression operator *(Expression left, Expression right) => Combine(left, ArithmeticOperator.Multiply, right);
  public static Expression operator /(Expression left, Expression right) => Combine(left, ArithmeticOperator.Divide, right);

  // A Comparison Answers a Filter, Which No `if` Accepts.
  public static Filter operator ==(Expression left, object? right) => left.Compare(FilterOperator.Eq, right);
  public static Filter operator !=(Expression left, object? right) => left.Compare(FilterOperator.Ne, right);
  public static Filter operator >(Expression left, object right) => left.Compare(FilterOperator.Gt, right);
  public static Filter operator >=(Expression left, object right) => left.Compare(FilterOperator.Ge, right);
  public static Filter operator <(Expression left, object right) => left.Compare(FilterOperator.Lt, right);
  public static Filter operator <=(Expression left, object right) => left.Compare(FilterOperator.Le, right);
  public Filter Contains(string text) => Compare(FilterOperator.Contains, text);
  public Filter Exists() => new(new() { Expression = Message.Clone(), Operator = FilterOperator.Exists });

  public override bool Equals(object? other) => other is Expression expression && Message.Equals(expression.Message);
  public override int GetHashCode() => Message.GetHashCode();

  private Expression Transform(TransformExpression transform)
  {
    transform.Input = Message.Clone();
    return new(new()
    {
      Label = Message.Label,
      Transform = transform
    }, Title);
  }

  private Expression Reduce(Aggregate kind, double percentile = 0) =>
    new(new()
    {
      Label = Message.Label,
      Aggregate = new AggregateExpression { Input = Message.Clone(), Kind = kind, Percentile = percentile }
    }, Title);

  private static Expression Combine(Expression left, ArithmeticOperator op, Expression right) => new(new()
  {
    Label = left.Message.Label,
    Arithmetic = new ArithmeticExpression { Left = left.Message.Clone(), Operator = op, Right = right.Message.Clone() }
  }, left.Message.Label);

  private Filter Compare(FilterOperator op, object? value) => value is Expression
    ? throw new ArgumentException("Compare Expression: Compare It With a Value, Not Another Expression")
    : new(new()
    {
      Expression = Message.Clone(),
      Operator = op,
      Value = Scalars.Encode(value)
    });
}

/// <summary>One declared field, as <c>Rail.Field(row => row.Voltage)</c> reads it; <typeparamref name="T"/> is the type of a value it holds.</summary>
/// <remarks>Anything computed from it is a plain <see cref="Expression"/>.</remarks>
public sealed class FieldExpression<T> : Expression
{
  internal FieldExpression(Expression field) : base(field.Message, field.Title)
  {
  }
}
