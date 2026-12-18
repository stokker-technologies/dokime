/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

namespace Dokime;

/// <summary>Arithmetic combines expressions row by row; an aggregate operand is one value over the whole run, so
/// <c>voltage - voltage.Median()</c> plots each sample's deviation from the run's median.</summary>
public sealed partial class DataExpression
{
  public static DataExpression operator +(DataExpression left, DataExpression right) => Combine(left, ArithmeticOperator.Add, right);
  public static DataExpression operator -(DataExpression left, DataExpression right) => Combine(left, ArithmeticOperator.Subtract, right);
  public static DataExpression operator *(DataExpression left, DataExpression right) => Combine(left, ArithmeticOperator.Multiply, right);
  public static DataExpression operator /(DataExpression left, DataExpression right) => Combine(left, ArithmeticOperator.Divide, right);

  /// <summary>A number is a literal operand.</summary>
  public static implicit operator DataExpression(double number) => new() { Literal = new Value { Number = number } };

  private static DataExpression Combine(DataExpression left, ArithmeticOperator op, DataExpression right) =>
    new()
    {
      Label = left.Label,
      Arithmetic = new ArithmeticExpression { Left = left.Clone(), Operator = op, Right = right.Clone() }
    };
}
