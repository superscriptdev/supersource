using System;
using System.Runtime.CompilerServices;

/// <summary>
/// Every test in this assembly, and every process its tests start, acts for no agent session, so a
/// suite run by an agent writes through a session as the tool it tests and not as that agent (Quire
/// docs/proposals/615). A test that wants an agent names one with `SUPERSOURCE_AGENT`.
/// </summary>
static class NoAgent
{
#pragma warning disable CA2255 // a test assembly is the place for this initializer
    [ModuleInitializer]
    internal static void Detach() => Environment.SetEnvironmentVariable(Supersource.Seam.AgentIdentity.IdVariable, Supersource.Seam.AgentIdentity.NoAgent);
#pragma warning restore CA2255
}
