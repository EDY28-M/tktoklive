// Pure helpers for the runtime settings form (no DOM), shared by the configuration page and node tests.
//
// The server is the source of truth: it validates again and persists to `.valentina/config.json`. These helpers only
// keep the operator UI honest (same ranges, same messages shape) and build the PATCH payload.

export const PROVIDERS = [
  { value: 'opencode', label: 'OpenCode (DeepSeek)', keyed: true },
  { value: 'anthropic', label: 'Anthropic (Claude)', keyed: true },
  { value: 'ollama', label: 'Ollama local', keyed: false },
  { value: 'rules', label: 'Sin modelo (contingencias)', keyed: false },
];

export const REASONING = ['auto', 'low', 'medium', 'high'];

export const RANGES = {
  voice_speed: [0.5, 1.5],
  voice_expressivity: [-2, 2],
  commercial_cooldown_secs: [30, 3600],
  idle_min_secs: [1, 300],
  idle_max_secs: [1, 900],
  max_consecutive: [1, 50],
  silence_hold_secs: [2, 120],
  llm_calls_per_min: [1, 60],
  token_budget_hour: [10000, 10000000],
};

export const NUMBER_FIELDS = Object.keys(RANGES);

const MODEL_PATTERN = /^[A-Za-z0-9._:\/-]{1,64}$/;

function roundNumber(value, digits = 2) {
  const number = Number(value);
  return Number.isFinite(number) ? Number(number.toFixed(digits)) : value;
}

// Operator overrides win; otherwise the live (effective) value; otherwise the documented default.
function pick(settings, effective, settingsKey, effectiveKey, fallback) {
  if (settings && settings[settingsKey] !== null && settings[settingsKey] !== undefined) {
    return settings[settingsKey];
  }
  if (effective && effectiveKey && effective[effectiveKey] !== null && effective[effectiveKey] !== undefined) {
    return effective[effectiveKey];
  }
  return fallback;
}

/// Flat values for the form inputs, preferring stored overrides and falling back to the live values.
export function settingsFormValues(config) {
  const settings = config && config.settings ? config.settings : {};
  const live = (config && config.effective) || {};
  const voice = live.voice || {};
  const pacing = live.pacing || {};
  const limits = live.limits || {};
  const provider = live.provider || {};
  return {
    provider: pick(settings, provider, 'provider', 'selected', 'opencode'),
    model: pick(settings, null, 'model', null, ''),
    reasoning: pick(settings, live, 'reasoning', 'reasoning', 'auto'),
    voice_model: pick(settings, voice, 'voice_model', 'model', 'flux-valentina-es'),
    voice_speed: roundNumber(pick(settings, voice, 'voice_speed', 'speed', 0.8), 2),
    voice_expressivity: pick(settings, voice, 'voice_expressivity', 'expressivity', 0),
    commercial_cooldown_secs: roundNumber(pick(settings, pacing, 'commercial_cooldown_secs', 'commercial_cooldown_secs', 240), 0),
    idle_min_secs: roundNumber(pick(settings, pacing, 'idle_min_secs', 'idle_min_secs', 6), 2),
    idle_max_secs: roundNumber(pick(settings, pacing, 'idle_max_secs', 'idle_max_secs', 55), 2),
    max_consecutive: roundNumber(pick(settings, pacing, 'max_consecutive', 'max_consecutive', 7), 0),
    silence_hold_secs: roundNumber(pick(settings, pacing, 'silence_hold_secs', 'silence_hold_secs', 9), 2),
    llm_calls_per_min: roundNumber(pick(settings, limits, 'llm_calls_per_min', 'llm_calls_per_min', 12), 0),
    token_budget_hour: roundNumber(pick(settings, limits, 'token_budget_hour', 'token_budget_hour', 500000), 0),
  };
}

/// Provider options for the select: availability comes from the server (credential presence).
export function providerOptions(config) {
  const statuses = (config && config.providers) || [];
  return PROVIDERS.map((provider) => {
    const status = statuses.find((entry) => entry.name === provider.value);
    const configured = status ? Boolean(status.configured) : !provider.keyed;
    return {
      value: provider.value,
      label: provider.label,
      configured,
      disabled: provider.keyed && !configured,
      defaultModel: status && status.default_model ? status.default_model : '',
    };
  });
}

function parseNumber(value, field, errors) {
  if (value === '' || value === null || value === undefined) return undefined;
  const number = Number(value);
  if (!Number.isFinite(number)) {
    errors.push({ field, message: 'debe ser un número' });
    return undefined;
  }
  const range = RANGES[field];
  if (number < range[0] || number > range[1]) {
    errors.push({ field, message: 'fuera de rango (' + range[0] + '–' + range[1] + ')' });
    return undefined;
  }
  return number;
}

/// Validates the raw form values and builds the PATCH object for `POST /api/config`.
export function parseSettingsForm(values) {
  const errors = [];
  const patch = {};

  const provider = String(values.provider || '').trim();
  if (provider) {
    if (!PROVIDERS.some((entry) => entry.value === provider)) {
      errors.push({ field: 'provider', message: 'proveedor no válido' });
    } else {
      patch.provider = provider;
    }
  }

  const model = String(values.model || '').trim();
  if (model) {
    if (!MODEL_PATTERN.test(model)) {
      errors.push({ field: 'model', message: 'caracteres no permitidos o más de 64 caracteres' });
    } else {
      patch.model = model;
    }
  }

  const reasoning = String(values.reasoning || '').trim();
  if (reasoning) {
    if (!REASONING.includes(reasoning)) {
      errors.push({ field: 'reasoning', message: 'valor de razonamiento no válido' });
    } else {
      patch.reasoning = reasoning;
    }
  }

  const voiceModel = String(values.voice_model || '').trim();
  if (voiceModel) {
    if (!MODEL_PATTERN.test(voiceModel)) {
      errors.push({ field: 'voice_model', message: 'caracteres no permitidos o más de 64 caracteres' });
    } else {
      patch.voice_model = voiceModel;
    }
  }

  for (const field of NUMBER_FIELDS) {
    const parsed = parseNumber(values[field], field, errors);
    if (parsed !== undefined) patch[field] = parsed;
  }

  if (
    patch.idle_min_secs !== undefined &&
    patch.idle_max_secs !== undefined &&
    patch.idle_max_secs < patch.idle_min_secs
  ) {
    errors.push({ field: 'idle_max_secs', message: 'no puede ser menor que el silencio mínimo' });
  }

  return { ok: errors.length === 0, patch, errors };
}

/// "flux-valentina-es · 0.8x · Exp 0"
export function formatVoice(config) {
  const voice = config && config.effective ? config.effective.voice : null;
  if (!voice) return '—';
  const speed = Number(voice.speed || 0).toFixed(2).replace(/0+$/, '').replace(/\.$/, '');
  const expressivity = Number.isFinite(Number(voice.expressivity)) ? Number(voice.expressivity) : 0;
  return [voice.model || '—', speed + 'x', 'Exp ' + expressivity].join(' · ');
}

/// Compact context size label used in the model dropdown ("1M ctx", "262k ctx").
export function formatModelContext(context) {
  const value = Number(context);
  if (!Number.isFinite(value) || value <= 0) return '';
  if (value >= 1000000) {
    const millions = (value / 1000000).toFixed(1).replace(/\.0$/, '');
    return millions + 'M ctx';
  }
  if (value >= 1000) return Math.round(value / 1000) + 'k ctx';
  return value + ' ctx';
}

/// Builds the options of the model selector from the provider catalog, keeping a selected custom id editable.
export function buildModelOptions(catalog, selected) {
  const source = catalog || {};
  const models = (Array.isArray(source.models) ? source.models : []).filter(
    (model) => !model.kind || model.kind === 'chat',
  );
  const defaultId = source.default_model || '';
  const options = [
    { value: '', label: defaultId ? 'Por defecto (' + defaultId + ')' : 'Por defecto del proveedor' },
  ];
  for (const model of models) {
    const context = formatModelContext(model.context);
    options.push({ value: model.id, label: (model.name || model.id) + (context ? ' · ' + context : '') });
  }
  options.push({ value: '__custom__', label: 'Otro modelo (escribir ID)…' });
  if (!selected) return { options, selectValue: '', customValue: '' };
  if (models.some((model) => model.id === selected)) return { options, selectValue: selected, customValue: '' };
  return { options, selectValue: '__custom__', customValue: selected };
}

/// One-line status for the model field (count of models or the provider error).
export function modelCatalogHint(catalog) {
  if (!catalog) return '';
  if (catalog.error) return catalog.error;
  const count = (catalog.models || []).filter((model) => !model.kind || model.kind === 'chat').length;
  return count ? count + ' modelos disponibles' : 'sin modelos disponibles';
}

/// "opencode/deepseek-v4.1-flash · listo · razonamiento auto"
export function formatBrain(config) {
  if (!config || !config.effective) return '—';
  const provider = config.effective.provider || {};
  const reasoning = config.effective.reasoning || 'auto';
  return [provider.label || '—', provider.state || '—', 'razonamiento ' + reasoning].join(' · ');
}

export function secretChips(config) {
  const secrets = (config && config.secrets) || {};
  return [
    { name: 'Deepgram', key: 'deepgram', ok: Boolean(secrets.deepgram) },
    { name: 'OpenCode', key: 'opencode', ok: Boolean(secrets.opencode) },
    { name: 'Anthropic', key: 'anthropic', ok: Boolean(secrets.anthropic) },
  ];
}

export function providerDefaultModel(config, provider) {
  const option = providerOptions(config).find((entry) => entry.value === provider);
  return option ? option.defaultModel : '';
}
