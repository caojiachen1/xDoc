/**
 * Title translation with retries and endpoint recovery.
 *
 * The LLM request is injected so the retry policy can be tested without a
 * running WebView or a live API key.
 */

export type FetchLike = (input: string, init?: RequestInit) => Promise<Response>;

export interface TitleTranslationSettings {
  vendor: string;
  baseUrl: string;
  model: string;
  vendorApiKeys: Record<string, string>;
}

export interface TranslateTitleOptions {
  fetchImpl: FetchLike;
  fallbackModels?: string[];
  maxAttempts?: number;
  timeoutMs?: number;
  sleep?: (ms: number) => Promise<void>;
  onModelChange?: (model: string) => void;
}

export interface TranslateTitleResult {
  translation: string;
  model: string;
  attempts: number;
}

export class TitleTranslationError extends Error {
  readonly status?: number;
  readonly code?: string;
  readonly retryable: boolean;

  constructor(message: string, opts: { status?: number; code?: string; retryable?: boolean } = {}) {
    super(message);
    this.name = "TitleTranslationError";
    this.status = opts.status;
    this.code = opts.code;
    this.retryable = opts.retryable ?? false;
  }
}

const CJK_RE = /[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]/;

export function containsChinese(text: string): boolean {
  return CJK_RE.test(text);
}

function normalizeTranslation(raw: string): string {
  let text = raw.trim();
  text = text.replace(/^```[a-z]*\s*/i, "").replace(/\s*```$/, "").trim();
  text = text.replace(/^(?:中文标题|中文翻译|翻译)\s*[:：]\s*/i, "").trim();
  if (
    text.length >= 2 &&
    ((text.startsWith('"') && text.endsWith('"')) ||
      (text.startsWith("“") && text.endsWith("”")) ||
      (text.startsWith("'") && text.endsWith("'")))
  ) {
    text = text.slice(1, -1).trim();
  }
  return text;
}

function isRetryableStatus(status: number): boolean {
  return status === 408 || status === 409 || status === 429 || status >= 500;
}

async function requestOnce(
  title: string,
  settings: TitleTranslationSettings,
  model: string,
  opts: Required<Pick<TranslateTitleOptions, "fetchImpl" | "timeoutMs">>,
): Promise<string> {
  const apiKey = settings.vendorApiKeys[settings.vendor];
  if (!apiKey) throw new TitleTranslationError("missing API key", { retryable: false });
  if (!settings.baseUrl) throw new TitleTranslationError("missing base URL", { retryable: false });

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), opts.timeoutMs);
  try {
    const baseUrl = settings.baseUrl.replace(/\/+$/, "");
    const body: Record<string, unknown> = {
      model,
      messages: [
        {
          role: "system",
          content:
            "你是一位专业的学术论文标题翻译专家。请将以下英文论文标题翻译成准确、流畅的中文。只输出翻译结果，不要任何额外内容。",
        },
        { role: "user", content: title },
      ],
      temperature: 0.3,
      max_tokens: 512,
      stream: false,
    };
    if (settings.vendor === "volcengine") {
      body.thinking = { type: "disabled" };
    }

    const resp = await opts.fetchImpl(`${baseUrl}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify(body),
      signal: controller.signal,
    });

    const rawBody = await resp.text();
    let parsed: {
      choices?: { message?: { content?: string }; finish_reason?: string }[];
      error?: { code?: string; message?: string };
    } = {};
    try {
      parsed = rawBody ? JSON.parse(rawBody) : {};
    } catch {
      // Keep the raw text for a useful error below.
    }

    if (!resp.ok) {
      const code = parsed.error?.code;
      const providerMessage = parsed.error?.message || rawBody.slice(0, 300);
      throw new TitleTranslationError(`LLM HTTP ${resp.status}: ${providerMessage}`, {
        status: resp.status,
        code,
        retryable: code === "InvalidEndpoint.ClosedEndpoint" || isRetryableStatus(resp.status),
      });
    }

    const choice = parsed.choices?.[0];
    const content = choice?.message?.content;
    if (!content || !content.trim()) {
      throw new TitleTranslationError(
        `empty translation (finish_reason=${choice?.finish_reason ?? "unknown"})`,
        { retryable: true },
      );
    }

    const translation = normalizeTranslation(content);
    if (!containsChinese(translation)) {
      throw new TitleTranslationError("translation contains no Chinese", { retryable: true });
    }
    return translation;
  } catch (err) {
    if (err instanceof TitleTranslationError) throw err;
    if (controller.signal.aborted) {
      throw new TitleTranslationError(`request timed out after ${opts.timeoutMs}ms`, {
        retryable: true,
      });
    }
    throw new TitleTranslationError(err instanceof Error ? err.message : String(err), {
      retryable: true,
    });
  } finally {
    clearTimeout(timer);
  }
}

const defaultSleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export async function translateTitleWithRetry(
  title: string,
  settings: TitleTranslationSettings,
  opts: TranslateTitleOptions,
): Promise<TranslateTitleResult> {
  const maxAttempts = Math.max(1, opts.maxAttempts ?? 3);
  const timeoutMs = opts.timeoutMs ?? 20_000;
  const sleep = opts.sleep ?? defaultSleep;
  const fallbackModels = (opts.fallbackModels ?? []).filter(
    (m) => m && m !== settings.model,
  );

  let model = settings.model;
  let fallbackIndex = 0;
  let usedFallback = false;

  for (let attempt = 1; attempt <= maxAttempts; attempt++) {
    try {
      const translation = await requestOnce(title, settings, model, {
        fetchImpl: opts.fetchImpl,
        timeoutMs,
      });
      if (usedFallback && model !== settings.model) {
        opts.onModelChange?.(model);
      }
      return { translation, model, attempts: attempt };
    } catch (err) {
      const error =
        err instanceof TitleTranslationError
          ? err
          : new TitleTranslationError(String(err), { retryable: false });

      // A retired Ark model/endpoint cannot be recovered by waiting; switch to
      // the current preset model immediately and retry.
      if (
        error.code === "InvalidEndpoint.ClosedEndpoint" &&
        fallbackIndex < fallbackModels.length
      ) {
        model = fallbackModels[fallbackIndex++];
        usedFallback = true;
        continue;
      }

      if (!error.retryable || attempt >= maxAttempts) throw error;
      await sleep(800 * 2 ** (attempt - 1));
    }
  }

  throw new TitleTranslationError("translation failed", { retryable: false });
}
