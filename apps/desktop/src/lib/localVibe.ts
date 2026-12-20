// Read only the discovery fields of Happy's provider-clis response.
// Desktop-only installations and model catalogs are local extensions.
type ProviderCli = {
  interface?: "available" | "unknown" | "missing" | "unsupported" | "detected";
  id: string;
  name: string;
  installation: {
    status: "installed" | "missing";
    version: string | null;
    source: string | null;
    desktopApp: string | null;
  };
  signIn: {
    status: "signed_in" | "signed_out" | "unknown";
    account: { plan: string | null } | null;
  };
  desktopInstalled?: boolean;
  apiKey?: boolean;
};

type Runtime = {
  name: string;
  desktop: boolean;
  cli: boolean;
  models: string[];
  limited: boolean;
};

export type Scan = { providerClis: ProviderCli[]; localModels?: Runtime[] };
export type Tool = Runtime & {
  id?: string;
  capability?: ProviderCli["interface"];
  runtime: boolean;
  version?: string | null;
  source?: string | null;
  login?: ProviderCli["signIn"]["status"];
  plan?: string | null;
  apiKey?: boolean;
};

const ids = new Set(["claude", "codex", "antigravity", "grok", "cursor"]);

export function readScan(scan: Scan): Tool[] {
  const tools: Tool[] = [];
  for (const cli of scan.providerClis) {
    if (!ids.has(cli.id)) continue;
    const { installation, signIn } = cli;
    tools.push({
      id: cli.id,
      capability: cli.interface,
      name: cli.name,
      cli: installation.status === "installed",
      desktop: !!cli.desktopInstalled || !!installation.desktopApp,
      login: signIn.status,
      version: installation.version,
      source: installation.source,
      plan: signIn.status === "signed_out" ? null : signIn.account?.plan,
      apiKey: cli.apiKey,
      runtime: false,
      models: [],
      limited: false,
    });
  }
  for (const runtime of scan.localModels ?? [])
    tools.push({ ...runtime, runtime: true });
  return tools;
}
