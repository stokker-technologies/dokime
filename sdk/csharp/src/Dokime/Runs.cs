// SPDX-License-Identifier: Apache-2.0

namespace Dokime;

/// <summary>
/// The replies to the prompts of one run by their text or label, as in <c>new Answers { ["Continue?"] = "Yes" }</c>, with
/// <paramref name="otherwise"/> asked for every other prompt. A name no prompt asked for is an error once the run ends.
/// </summary>
public sealed class Answers(Func<PromptQuestion, Task<PromptAnswer>>? otherwise = null)
{
  private readonly Dictionary<string, PromptAnswer> named = [];
  private readonly HashSet<string> unasked = [];

  public PromptAnswer this[string prompt]
  {
    set
    {
      named[prompt] = value;
      unasked.Add(prompt);
    }
  }

  internal async Task<PromptAnswer> ReplyAsync(PromptQuestion question)
  {
    foreach (var name in new[] { question.Text, question.Label })
      if (named.TryGetValue(name, out var answer))
      {
        unasked.Remove(name);
        return answer;
      }
    var missing = question.Text.Length > 0 ? question.Text : question.Label;
    return otherwise is not null ? await otherwise(question)
      : throw new ArgumentException($"Answer Prompt {missing}: The Run Asked This Without a Prepared Answer; Add It to Answers Under That Name");
  }

  internal void Settle()
  {
    if (unasked.Count > 0)
      throw new ArgumentException($"Answer Prompts: No Prompt Asked {string.Join(", ", unasked.Order(StringComparer.Ordinal))}; Name Each Answer After Its Prompt's Text or Label");
  }
}

internal static class Runs
{
  internal static async Task<IReadOnlyList<Execution>> RunAsync(Client client, IReadOnlyList<Case> cases, Answers? answers, CancellationToken cancellationToken)
  {
    // Without Answers, a Handler Given to OnPrompt Keeps Replying; Without One Either, a Prompt Stops the Run.
    var prepared = answers ?? (client.AnswersPrompts ? null : new Answers());
    var cycle = await client.CycleAsync(cases[0].Label, cancellationToken: cancellationToken);
    var executions = new List<Execution>();
    foreach (var value in cases)
    {
      var execution = await cycle.ExecutionAsync(value, cancellationToken: cancellationToken);
      executions.Add(execution);
      await CompleteAsync(client, execution, prepared, cancellationToken);
    }
    await cycle.SealAsync(cancellationToken: cancellationToken);
    prepared?.Settle();
    return executions;
  }

  private static async Task CompleteAsync(Client client, Execution execution, Answers? answers, CancellationToken cancellationToken)
  {
    if (answers is null)
    {
      await FinishAsync(execution, cancellationToken);
      return;
    }
    using var stopped = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
    client.Running[execution.Identifier] = true;
    var asking = client.AnswerPromptsAsync(_ => answers.ReplyAsync, execution.Identifier, stopped.Token);
    var running = FinishAsync(execution, cancellationToken);
    try
    {
      if (await Task.WhenAny(asking, running) == asking && !running.IsCompleted)
      {
        // Nobody Can Answer Any More: End the Run Before Saying Why.
        await Task.WhenAny(execution.StopAsync(cancellationToken: cancellationToken));
        await Task.WhenAny(running);
        await asking;
        throw new InvalidDataException("Answer Prompts: Run Again; the Host Ended the Watch of Its Prompts");
      }
      await running;
    }
    finally
    {
      await stopped.CancelAsync();
      await Task.WhenAny(asking);
      client.Running.TryRemove(execution.Identifier, out _);
    }
  }

  private static async Task FinishAsync(Execution execution, CancellationToken cancellationToken)
  {
    await foreach (var _ in execution.RunAsync(cancellationToken: cancellationToken))
    {
    }
    await execution.SealAsync(cancellationToken: cancellationToken);
  }
}
