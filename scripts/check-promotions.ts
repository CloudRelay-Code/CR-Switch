import { neutralProviderLink } from "../src/utils/providerLinks.ts";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const referralParameters =
  /^(?:aff|affiliate|invitecode|referral(?:_code)?|track_id|utm_(?:source|campaign|medium|content|term)|ic)$/i;
const referralPath =
  /\/(?:invite|invite-code|referral|agent-register)\/[^/]+|\/(?:r|i)\/cc[-_]?switch\b/i;

export function isReferralUrl(value: string): boolean {
  let url: URL;
  try {
    url = new URL(value.replace(/&amp;/g, "&"));
  } catch {
    return false;
  }
  if (neutralProviderLink(url.href) !== url.href) return true;
  for (const [name, parameter] of url.searchParams) {
    if (/[?&](?:aff|invitecode|referral_code|utm_source)=/i.test(parameter))
      return true;
    if (referralParameters.test(name)) return true;
    if (
      /^(?:source|ref|from|channel|partner|coupon)$/i.test(name) &&
      /cc[-_ ]?switch/i.test(parameter)
    )
      return true;
  }
  return referralPath.test(url.pathname);
}

const activeOffer =
  /注册即享(?:专属)?折扣|註冊即享(?:專屬)?折扣|通过此链接注册(?:即可|可获)|use (?:promo )?code [^\n]{1,32} for \d+% off|register (?:using|with) (?:this|our) link[^\n]{0,80}\d+% off/i;
const sponsorImage =
  /(?:[!\]]\(|(?:src|href|srcset)\s*=\s*["'])[^)\s"'<>]*assets\/partners\//i;
const imageReferences =
  /!\[[^\]\n]*\]\(\s*<?[^\s)>]+|^[ \t]{0,3}\[[^\]\n]+\]:[ \t]*<?[^\s>]+|\bsrc(?:set)?\s*=\s*(?:"[^"]+"|'[^']+'|[^\s>]+)/gim;
const upstreamImage =
  /^https?:\/\/(?:raw\.githubusercontent\.com\/farion1231\/cc-switch\/|github\.com\/farion1231\/cc-switch\/(?:raw|blob|releases\/download)\/)[^?#]+\.(?:png|jpe?g|gif|webp|svg|avif|ico|bmp)(?:[?#]|$)/i;
const webUrl = /https?:\/\/[^\s<>"'`\])]+/gi;

export function findPromotions(content: string): string[] {
  const findings: string[] = [];
  for (const reference of content.matchAll(imageReferences)) {
    if (
      (reference[0].match(webUrl) ?? []).some((url) => upstreamImage.test(url))
    ) {
      const lineNumber = content.slice(0, reference.index).split("\n").length;
      findings.push(`${lineNumber}: use a local copy of the upstream image`);
    }
  }
  for (const [index, line] of content.split(/\r?\n/).entries()) {
    if (sponsorImage.test(line)) findings.push(`${index + 1}: sponsor artwork`);
    if (activeOffer.test(line))
      findings.push(`${index + 1}: promotional invitation`);
    if ((line.match(webUrl) ?? []).some(isReferralUrl))
      findings.push(`${index + 1}: referral URL`);
  }
  return findings;
}

function checkFiles(files: string[]): boolean {
  let passed = true;
  for (const file of files) {
    for (const finding of findPromotions(readFileSync(file, "utf8"))) {
      console.error(`${file}:${finding}`);
      passed = false;
    }
  }
  return passed;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(resolve(process.argv[1])).href
) {
  const explicitFiles = process.argv.slice(2);
  const files = explicitFiles.length
    ? explicitFiles
    : execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
        .split("\0")
        .filter(
          (file) =>
            /\.md$/i.test(file) ||
            file === "deplink.html" ||
            /^src\/(?:whats-new|i18n\/locales)\/.*\.json$/.test(file),
        );
  if (!checkFiles(files)) process.exitCode = 1;
}
