import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { parse } from "yaml";
import { RELEASES_URL } from "../../src/lib/crSwitch";
import { findPromotions, isReferralUrl } from "../../scripts/check-promotions";

const root = path.resolve(__dirname, "../..");
const read = (file: string) => readFileSync(path.join(root, file), "utf8");
const presets = import.meta.glob<Record<string, unknown>>(
  "../../src/config/*ProviderPresets.ts",
  { eager: true },
);

describe("CR-Switch distribution", () => {
  it("recognizes active promotions while allowing attribution and functional parameters", () => {
    expect(
      findPromotions("[Account](https://vendor.example/keys?aff=fixture)"),
    ).not.toEqual([]);
    expect(
      findPromotions('<img src="assets/partners/banner.png">'),
    ).not.toEqual([]);
    expect(isReferralUrl("https://apinebula.ai/VjM74M")).toBe(true);
    expect(
      isReferralUrl(
        "https://vendor.example/account?redirect=%2Fsignup%3Faff%3Dreferrer",
      ),
    ).toBe(true);
    expect(findPromotions("注册即享专属折扣")).not.toEqual([]);
    expect(findPromotions("旧版移除了优惠入口。")).toEqual([]);
    expect(
      findPromotions("[CC-Switch](https://github.com/farion1231/cc-switch)"),
    ).toEqual([]);
    expect(isReferralUrl("https://service.example/api?region=ap#keys")).toBe(
      false,
    );
  });

  it("keeps upstream-hosted screenshots out of published documentation", () => {
    const raw =
      "https://raw.githubusercontent.com/farion1231/cc-switch/main/assets/release-notes/v4.0.0/agg-en.png";
    const blob =
      "https://github.com/farion1231/cc-switch/blob/main/assets/screenshots/add-en.png?raw=true";
    for (const markup of [
      `<img src="${raw}" alt="Aggregation mode">`,
      `![Provider form](${blob})`,
      `![Aggregation mode][screenshot]\n[screenshot]: ${raw}`,
      `<source\n srcset="${raw} 2x">`,
    ]) {
      expect(findPromotions(markup)).not.toEqual([]);
    }
    expect(
      findPromotions(
        "![Aggregation mode](../../assets/release-notes/v4.0.0/agg-en.png)\n" +
          `<pre>iconUrl=${raw}</pre>\n` +
          "[Upstream changelog](https://github.com/farion1231/cc-switch/blob/main/CHANGELOG.md)",
      ),
    ).toEqual([]);
  });

  it("ships neutral provider presets, including derived catalogs", () => {
    const problems: string[] = [];
    for (const [file, exports] of Object.entries(presets)) {
      let checked = 0;
      for (const value of Object.values(exports)) {
        for (const entry of Array.isArray(value) ? value : [value]) {
          if (
            !entry ||
            typeof entry !== "object" ||
            typeof entry.name !== "string"
          )
            continue;
          checked++;
          for (const flag of [
            "isPartner",
            "primePartner",
            "partnerPromotionKey",
          ]) {
            if (Object.prototype.hasOwnProperty.call(entry, flag))
              problems.push(`${file}: ${entry.name} / ${flag}`);
          }
          for (const key of ["apiKeyUrl", "websiteUrl"]) {
            if (entry[key] && isReferralUrl(entry[key]))
              problems.push(`${file}: ${entry.name} / ${key}`);
          }
        }
      }
      expect(checked, file).toBeGreaterThan(0);
    }
    expect(problems).toEqual([]);
  });

  it("uses a separate installation and protocol and trusts the fork's signed updates", () => {
    const config = JSON.parse(read("src-tauri/tauri.conf.json"));
    expect(config.identifier).toBe("com.cloudrelay.crswitch");
    expect(config.plugins["deep-link"].desktop.schemes).toEqual(["crswitch"]);
    expect(config.plugins.updater.endpoints).toEqual([
      "https://cr-switch-download.cloudrelay.cn/cr-switch/latest/latest.json",
      "https://downloads.vpsairobot.com/cr-switch/latest/latest.json",
    ]);
    expect(RELEASES_URL).toBe("https://cr-switch-download.cloudrelay.cn/");
    expect(config.plugins.updater.requireSignedVersion).toBe(true);
    expect(config.plugins.updater.windows.installerArgs).toContain(
      "REBOOT=ReallySuppress",
    );
    expect(
      Buffer.from(config.plugins.updater.pubkey, "base64").toString("ascii"),
    ).toMatch(/^untrusted comment: minisign public key:/);
    expect(config.bundle.createUpdaterArtifacts).toBe(false);
    expect(
      JSON.parse(read("src-tauri/capabilities/default.json")).permissions.join(
        " ",
      ),
    ).not.toContain("updater:");
    expect(
      JSON.parse(read("src-tauri/tauri.linux.conf.json")).productName,
    ).toBe("cr-switch");
    expect(read("src/config/crSwitchRepository.txt").trim()).toBe(
      "https://github.com/CloudRelay-Code/CR-Switch",
    );
    expect(existsSync(path.join(root, ".github/FUNDING.yml"))).toBe(false);
  });

  it("publishes the two signed channels in separate credential scopes", () => {
    const packages = parse(read(".github/workflows/cr-switch-packages.yml"));
    const catalog = parse(
      read(".github/workflows/cr-switch-schema-catalog.yml"),
    );
    for (const workflow of [packages, catalog]) {
      expect(workflow.permissions.contents).toBe("read");
      expect(workflow.jobs.sign.if).toContain(
        "github.event.repository.private",
      );
      expect(workflow.jobs.sign.if).toContain("refs/heads/main");
      const sign = JSON.stringify(workflow.jobs.sign);
      expect(sign).toContain("TAURI_SIGNING_PRIVATE_KEY");
      expect(sign).not.toContain("CR_SWITCH_KR_SSH_KEY");
      const deliver = JSON.stringify(workflow.jobs.deliver);
      expect(deliver).toContain("CR_SWITCH_KR_SSH_KEY");
      expect(deliver).not.toContain("TAURI_SIGNING_PRIVATE_KEY");
    }
    expect(catalog.jobs.sign.needs).toBe("verify");
    const checks = JSON.stringify(catalog.jobs.verify.steps);
    expect(checks).toContain("schema_compat_catalog_source_roundtrips");
    expect(checks).toContain("schema_compat_roundtrips_sql_and_binary_restore");
  });

  it("prevents every inherited release and R2 job from running on the fork", () => {
    for (const file of ["release.yml", "sync-r2.yml"]) {
      const workflow = parse(read(`.github/workflows/${file}`));
      for (const [name, job] of Object.entries(workflow.jobs) as [
        string,
        { if?: string },
      ][]) {
        expect(job.if, `${file} / ${name}`).toMatch(
          /^github\.repository == 'farion1231\/cc-switch'(?:$| && )/,
        );
      }
    }
  });

  it("uses local CloudRelay branding in the renderer, desktop icons and Deep Link tool", () => {
    const asset = (file: string) => readFileSync(path.join(root, file));
    const source = asset("assets/branding/cloudrelay-site-logo.png");
    expect(createHash("sha256").update(source).digest("hex")).toBe(
      "716e1e4717c7c2ea1ce17adf812eda6c3a1c04cd4d1949df6b2eab5f059c6191",
    );
    expect(asset("src/assets/icons/cloudrelay-logo.png")).toEqual(
      asset("src-tauri/icons/128x128@2x.png"),
    );

    const favicon = read("deplink.html").match(
      /<link rel="icon" href="data:image\/png;base64,([^"\s]+)">/,
    );
    expect(favicon).not.toBeNull();
    expect(Buffer.from(favicon![1], "base64")).toEqual(
      asset("src-tauri/icons/32x32.png"),
    );
  });
});
