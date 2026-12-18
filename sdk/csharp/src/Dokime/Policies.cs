// SPDX-License-Identifier: Apache-2.0

using System.Reflection;
using Google.Protobuf.WellKnownTypes;

namespace Dokime.Operations;

/// <summary>Attempts and host-clock backoff between them; a <c>Maximum</c> selects exponential backoff.</summary>
public sealed record RetryPolicy(uint TotalAttempts, TimeSpan Initial = default, TimeSpan? Maximum = null, bool DeterministicJitter = false)
{
  internal Harmos.RetryPolicy ToWire() => new()
  {
    TotalAttempts = TotalAttempts,
    Initial = TotalAttempts > 1 ? Duration.FromTimeSpan(Initial) : null,
    Maximum = Maximum is null ? null : Duration.FromTimeSpan(Maximum.Value),
    DeterministicJitter = DeterministicJitter,
  };
}

/// <summary>How the host bounds and retries an operation; unset fields keep the callee's declared values on a call.</summary>
/// <remarks>Retries take effect only on a replay-safe operation. The host validates the policy when the plugin registers.</remarks>
public sealed record OperationPolicy(TimeSpan? Timeout = null, TimeSpan? AttemptTimeout = null, TimeSpan? CancellationTimeout = null, RetryPolicy? Retries = null)
{
  // One Attempt and No Backoff; the Callee's Declared Timeouts Still Apply.
  public static OperationPolicy NoRetry { get; } = new(Retries: new RetryPolicy(1));

  public static implicit operator Harmos.OperationPolicy?(OperationPolicy? policy) => policy?.ToWire();

  internal Harmos.OperationPolicy ToWire() => new()
  {
    Timeout = Timeout is null ? null : Duration.FromTimeSpan(Timeout.Value),
    AttemptTimeout = AttemptTimeout is null ? null : Duration.FromTimeSpan(AttemptTimeout.Value),
    CancellationTimeout = CancellationTimeout is null ? null : Duration.FromTimeSpan(CancellationTimeout.Value),
    Retries = Retries?.ToWire(),
  };
}

/// <summary>Declares an operation, step or criterion's policy and replay safety.</summary>
/// <remarks><c>Policy</c> names a static <see cref="OperationPolicy"/> field or property of the declaring type, such as <c>nameof(Retried)</c>.</remarks>
public abstract class PolicyAttribute : Attribute
{
  public string? Policy
  {
    get; set;
  }
  public bool ReplaySafe
  {
    get; set;
  }
  internal OperationPolicy? Resolve(System.Type owner)
  {
    if (Policy is null)
      return null;
    const BindingFlags members = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.FlattenHierarchy;
    var value = owner.GetField(Policy, members)?.GetValue(null) ?? owner.GetProperty(Policy, members)?.GetValue(null);
    return value as OperationPolicy
      ?? throw new ArgumentException($"Declare Operation Policy: Name a Static OperationPolicy Member of {owner.Name} Instead of {Policy}");
  }
}
