import test from 'node:test';
import assert from 'node:assert/strict';

import {
  buildModelOptions,
  formatBrain,
  formatModelContext,
  formatVoice,
  modelCatalogHint,
  parseSettingsForm,
  providerDefaultModel,
  providerOptions,
  secretChips,
  settingsFormValues,
} from '../js/config-form.js';

const config = {
  settings: { provider: 'opencode', reasoning: 'auto', voice_speed: 0.8 },
  effective: {
    provider: { selected: 'opencode', label: 'opencode/deepseek-v4.1-flash', state: 'listo' },
    reasoning: 'auto',
    voice: { model: 'flux-valentina-es', speed: 0.8, expressivity: 0 },
    pacing: { idle_min_secs: 6, idle_max_secs: 55, max_consecutive: 7, silence_hold_secs: 9, commercial_cooldown_secs: 240 },
    limits: { llm_calls_per_min: 12, token_budget_hour: 500000 },
  },
  providers: [
    { name: 'opencode', configured: true, default_model: 'deepseek-v4.1-flash' },
    { name: 'anthropic', configured: false, default_model: 'claude-opus-5-5' },
    { name: 'ollama', configured: true, default_model: 'qwen2.5:7b' },
    { name: 'rules', configured: true, default_model: '' },
  ],
  secrets: { deepgram: true, opencode: true, anthropic: false },
  paths: { settings: '.valentina/config.json', memory: '.valentina/memory.json' },
};

test('fills the form preferring stored overrides over live values', () => {
  const values = settingsFormValues(config);
  assert.equal(values.provider, 'opencode');
  assert.equal(values.reasoning, 'auto');
  assert.equal(values.voice_speed, 0.8);
  assert.equal(values.voice_expressivity, 0);
  // f32 artifacts from the API are rounded for the inputs
  assert.equal(settingsFormValues({ settings: {}, effective: { ...config.effective, voice: { ...config.effective.voice, speed: 0.800000011920929 } } }).voice_speed, 0.8);
  assert.equal(values.idle_min_secs, 6);
  assert.equal(values.idle_max_secs, 55);
  assert.equal(values.token_budget_hour, 500000);
  // model is empty until the operator types one (placeholder shows the provider default)
  assert.equal(values.model, '');
  const partial = settingsFormValues({ settings: {}, effective: config.effective });
  assert.equal(partial.voice_speed, 0.8);
});

test('provider options expose availability and defaults', () => {
  const options = providerOptions(config);
  const opencode = options.find((option) => option.value === 'opencode');
  const anthropic = options.find((option) => option.value === 'anthropic');
  const ollama = options.find((option) => option.value === 'ollama');
  assert.equal(opencode.disabled, false);
  assert.equal(anthropic.disabled, true, 'a keyed provider without credentials cannot be selected');
  assert.equal(ollama.disabled, false);
  assert.equal(providerDefaultModel(config, 'ollama'), 'qwen2.5:7b');
  assert.equal(providerDefaultModel(config, 'nope'), '');
});

test('parses a valid form into a patch and omits empty numeric fields', () => {
  const { ok, patch, errors } = parseSettingsForm({
    provider: 'opencode',
    model: '  ',
    reasoning: 'high',
    voice_model: 'flux-valentina-es',
    voice_speed: '0.8',
    voice_expressivity: '0',
    commercial_cooldown_secs: '240',
    idle_min_secs: '6',
    idle_max_secs: '55',
    max_consecutive: '7',
    silence_hold_secs: '9',
    llm_calls_per_min: '12',
    token_budget_hour: '500000',
  });
  assert.equal(ok, true);
  assert.deepEqual(errors, []);
  assert.equal(patch.provider, 'opencode');
  assert.equal(patch.model, undefined, 'empty model means provider default');
  assert.equal(patch.reasoning, 'high');
  assert.equal(patch.voice_speed, 0.8);
  assert.equal(patch.idle_min_secs, 6);
  assert.equal(patch.token_budget_hour, 500000);
});

test('rejects out-of-range and malformed values with field errors', () => {
  const cases = [
    [{ voice_speed: '2' }, 'voice_speed'],
    [{ voice_expressivity: '5' }, 'voice_expressivity'],
    [{ commercial_cooldown_secs: '5' }, 'commercial_cooldown_secs'],
    [{ max_consecutive: '0' }, 'max_consecutive'],
    [{ llm_calls_per_min: '0' }, 'llm_calls_per_min'],
    [{ token_budget_hour: '1' }, 'token_budget_hour'],
    [{ provider: 'skynet' }, 'provider'],
    [{ reasoning: 'ultra' }, 'reasoning'],
    [{ model: 'modelo con espacios' }, 'model'],
    [{ voice_model: '' }, null],
    [{ idle_min_secs: '60', idle_max_secs: '10' }, 'idle_max_secs'],
    [{ voice_speed: 'abc' }, 'voice_speed'],
  ];
  for (const [values, field] of cases) {
    const result = parseSettingsForm({ provider: 'opencode', ...values });
    if (field === null) {
      assert.equal(result.ok, true);
      continue;
    }
    assert.equal(result.ok, false, JSON.stringify(values));
    assert.ok(result.errors.some((error) => error.field === field), JSON.stringify(values) + ' → ' + JSON.stringify(result.errors));
  }
});

test('formats the voice, the brain and the credential chips', () => {
  assert.equal(formatVoice(config), 'flux-valentina-es · 0.8x · Exp 0');
  assert.match(formatBrain(config), /opencode\/deepseek-v4\.1-flash · listo · razonamiento auto/);
  assert.deepEqual(
    secretChips(config).map((chip) => [chip.name, chip.ok]),
    [['Deepgram', true], ['OpenCode', true], ['Anthropic', false]],
  );
  assert.equal(formatVoice(null), '—');
  assert.equal(formatBrain(null), '—');
});

test('builds the model selector from the provider catalog', () => {
  const catalog = {
    provider: 'opencode',
    default_model: 'deepseek-v4.1-flash',
    models: [
      { id: 'deepseek-v4.1-flash', name: 'DeepSeek V4.1 Flash 1017', kind: 'chat', context: 1000000 },
      { id: 'deepseek-v4-pro', name: 'DeepSeek V4 Pro', kind: 'chat', context: 1000000 },
      { id: 'text-embedding-3-small', name: 'text-embedding-3-small', kind: 'embedding' },
    ],
  };
  const view = buildModelOptions(catalog, 'deepseek-v4-pro');
  assert.equal(view.selectValue, 'deepseek-v4-pro');
  assert.equal(view.customValue, '');
  const values = view.options.map((option) => option.value);
  assert.deepEqual(values, ['', 'deepseek-v4.1-flash', 'deepseek-v4-pro', '__custom__']);
  assert.match(view.options[1].label, /DeepSeek V4\.1 Flash 1017 · 1M ctx/);

  const defaultView = buildModelOptions(catalog, '');
  assert.equal(defaultView.selectValue, '');
  assert.match(defaultView.options[0].label, /Por defecto \(deepseek-v4\.1-flash\)/);

  const custom = buildModelOptions(catalog, 'mi-modelo-propio');
  assert.equal(custom.selectValue, '__custom__');
  assert.equal(custom.customValue, 'mi-modelo-propio');

  assert.equal(formatModelContext(1048576), '1M ctx');
  assert.equal(formatModelContext(262144), '262k ctx');
  assert.equal(formatModelContext(64000), '64k ctx');
  assert.equal(formatModelContext(undefined), '');
  assert.equal(modelCatalogHint(catalog), '2 modelos disponibles');
  assert.equal(modelCatalogHint({ error: 'sin clave' }), 'sin clave');
  assert.equal(modelCatalogHint({ models: [] }), 'sin modelos disponibles');
});
