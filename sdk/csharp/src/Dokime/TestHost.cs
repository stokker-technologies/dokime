// SPDX-License-Identifier: Apache-2.0

using System.ComponentModel;
using System.Diagnostics;

namespace Dokime.Testing;

/// <summary>
/// An empty host for one test, as in <c>await using var host = await TestHost.StartAsync();</c>. The installed <c>dokime</c>
/// command serves it from a temporary folder with credentials of its own and deletes the folder when it is disposed.
/// </summary>
public sealed class TestHost : IAsyncDisposable
{
  private readonly Process process;
  private TestHost(Process process, Client client)
  {
    this.process = process;
    Client = client;
  }
  public Client Client
  {
    get;
  }

  public static async Task<TestHost> StartAsync(CancellationToken cancellationToken = default)
  {
    var start = new ProcessStartInfo("dokime", ["server", "--throwaway", "--stop-on-input-end"]) { RedirectStandardInput = true, RedirectStandardOutput = true, UseShellExecute = false, CreateNoWindow = true };
    Process process;
    try
    {
      process = Process.Start(start)!;
    }
    catch (Win32Exception error)
    {
      throw new InvalidOperationException("Start Test Host: Put the dokime Command on PATH; Install It as https://github.com/stokker-technologies/dokime#install Describes", error);
    }
    try
    {
      if (await process.StandardOutput.ReadLineAsync(cancellationToken) is not { Length: > 0 } endpoint)
      {
        await process.WaitForExitAsync(cancellationToken);
        throw new InvalidOperationException($"Start Test Host: dokime Ended With Exit Code {process.ExitCode}; Its Message Is Above, and One Older Than This SDK Needs an Update");
      }
      return new TestHost(process, await Client.ConnectAsync(new ConnectionSettings { Remote = endpoint }, cancellationToken));
    }
    catch
    {
      process.StandardInput.Close();
      process.Dispose();
      throw;
    }
  }

  public async ValueTask DisposeAsync()
  {
    try
    {
      await Client.CloseAsync();
    }
    finally
    {
      // The Host Ends When Its Input Closes, Here or When This Process Is Gone.
      process.StandardInput.Close();
      await process.WaitForExitAsync();
    }
    var code = process.ExitCode;
    process.Dispose();
    if (code != 0)
      throw new InvalidOperationException($"Stop Test Host: dokime Ended With Exit Code {code}; Its Message Is Above");
  }
}
