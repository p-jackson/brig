// Loopback rehearsal: the exporter library Claude Code bundles, configured by
// the same environment variables, emitting one request-shaped record every
// 2 seconds. emit.mjs <seconds> <id-prefix>
import { diag, DiagConsoleLogger, DiagLogLevel } from '@opentelemetry/api';
import { LoggerProvider, BatchLogRecordProcessor } from '@opentelemetry/sdk-logs';
import { OTLPLogExporter } from '@opentelemetry/exporter-logs-otlp-grpc';
diag.setLogger(new DiagConsoleLogger(), DiagLogLevel.DEBUG);
const [seconds, prefix] = [Number(process.argv[2] ?? 20), process.argv[3] ?? 'js'];
const provider = new LoggerProvider({
  processors: [new BatchLogRecordProcessor({ exporter: new OTLPLogExporter(), scheduledDelayMillis: 5000 })],
});
const logger = provider.getLogger('com.anthropic.claude_code.events', 'rehearsal');
let seq = 0;
const timer = setInterval(() => {
  seq += 1;
  logger.emit({
    body: 'claude_code.api_request',
    attributes: {
      'session.id': 'js-rehearsal', request_id: `req_${prefix}_${seq}`, model: 'claude-sonnet-5-6',
      speed: 'normal', query_source: 'repl_main_thread', input_tokens: 8, output_tokens: 1,
      cache_read_tokens: 0, cache_creation_tokens: 0, duration_ms: 846, cost_usd_micros: 13,
    },
  });
  console.log(`${Date.now()} emitted ${seq}`);
}, 2000);
setTimeout(async () => { clearInterval(timer); await provider.shutdown(); console.log('shut down'); }, seconds * 1000);
