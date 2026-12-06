

  /*
   * Stepwise is a self-contained runtime injected into ChatGPT's renderer.
   * It owns the floating shell, Stepwise suggestions, and Answer Outline;
   * the Manager only supplies settings and the page bridge supplies requests.
   *
   * The important invariants are:
   * - only one live instance, root, style element, and observer may exist;
   * - Stepwise and Outline can be enabled independently;
   * - passive page scrolling never changes the pinned answer context;
   * - asynchronous results must match the answer, request, feature epoch,
   *   and runtime generation that created them;
   * - every view or shell transition must settle, cancel, or time out cleanly.
   */

  // Runtime identity, DOM markers, storage keys, and stable UI dimensions.
  const API_KEY = "__codexStepwisePanel";

  const PAYLOAD_ATTR = "data-codex-stepwise-payload";

  const MIN_OUTLINE_ITEMS = 2;

  const MAX_OUTLINE_ITEMS = 24;

  const MAX_OUTLINE_TITLE_LEN = 56;

  const MIN_OUTLINE_TITLE_LEN = 2;

  const OUTLINE_SEMANTIC_HEADING_SELECTOR = "h1,h2,h3,h4,h5,h6,[role='heading']";

  const OUTLINE_PSEUDO_HEADING_SELECTOR = "p,div,li,strong,b";

  const OUTLINE_TABLE_SELECTOR = [
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "[role='table']",
    "[role='row']",
    "[role='cell']",
    "[role='columnheader']",
    "[role='rowheader']",
  ].join(",");

  const OUTLINE_PSEUDO_MIN_SCORE = 24;

  const MAX_PROMPT_SUMMARY_LENGTH = 72;


  // Re-injection replaces stale instances instead of layering another UI on top.
  const previous = window[API_KEY];


  // Shared text and numeric helpers keep DOM extraction and persisted values bounded.
  function normalizeText(value) {
    return String(value || "")
      .replace(/\u00a0/g, " ")
      .replace(/[ \t]+\n/g, "\n")
      .replace(/\n{3,}/g, "\n\n")
      .replace(/[ \t]{2,}/g, " ")
      .trim();
  }


  function clamp(value, min, max) {
    return Math.min(max, Math.max(min, value));
  }
