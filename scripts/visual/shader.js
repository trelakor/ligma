// What the recordings have in place of Figma's shaders, which capture.py puts
// in for the code of any a scene has: stripes whose width, slant and color
// follow from the shader's settings, over what the layer drew, if anything.
// Works as Figma has shaders work, with `setup` and `render`
const WGSL = `
struct Settings { seed: f32, scale: f32, size: vec2f };
@group(0) @binding(0) var input: texture_2d<f32>;
@group(0) @binding(1) var<uniform> settings: Settings;
@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32(i32(i) / 2) * 4.0 - 1.0, f32(i32(i) % 2) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn pixel(@builtin(position) at: vec4f) -> @location(0) vec4f {
  let here = at.xy / settings.scale;
  let wide = 6.0 + settings.seed * 14.0;
  let on = floor((here.x + here.y * (settings.seed * 2.0 - 1.0)) / wide);
  let odd = on - 2.0 * floor(on / 2.0);
  let stripe = mix(vec3f(0.1, 0.3 + settings.seed * 0.6, 0.9), vec3f(1.0, 0.85 - settings.seed * 0.5, 0.2), odd);
  let under = textureLoad(input, vec2i(at.xy), 0);
  // Where there's a layer, only where it is, half see-through over it
  if (textureLoad(input, vec2i(settings.size / 2.0), 0).a == 0.0) { return vec4f(stripe * (at.y / settings.size.y), 1.0); }
  return vec4f(mix(under.rgb, stripe * under.a, 0.5), under.a);
}`;

// Every number in the settings adds to it, so any change shows
function seedOf(settings) {
  let sum = 0.37;
  const add = (value, by) => {
    if (typeof value === "number" && Number.isFinite(value)) sum += value * by;
    else if (typeof value === "boolean") sum += value ? 0.13 * by : 0;
    else if (value && typeof value === "object") Object.values(value).forEach((value, i) => add(value, by * (0.618 + i * 0.1)));
  };
  add(settings, 1);
  return sum - Math.floor(sum);
}

function setup(device, frame) {
  const module = device.createShaderModule({ code: WGSL });
  frame.state = {
    pipeline: device.createRenderPipeline({
      layout: "auto",
      vertex: { module, entryPoint: "corner" },
      fragment: { module, entryPoint: "pixel", targets: [{ format: "rgba8unorm" }] },
      primitive: { topology: "triangle-list" },
    }),
    settings: device.createBuffer({ size: 16, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST }),
  };
}

function render(device, frame) {
  const { pipeline, settings } = frame.state;
  const { input, output } = frame;
  device.queue.writeBuffer(settings, 0, new Float32Array([seedOf(frame.params), frame.renderScale, output.width, output.height]));
  const entries = [{ binding: 0, resource: input.createView() }, { binding: 1, resource: { buffer: settings } }];
  const encoder = device.createCommandEncoder();
  const pass = encoder.beginRenderPass({ colorAttachments: [{ view: output.createView(), loadOp: "clear", storeOp: "store", clearValue: { r: 0, g: 0, b: 0, a: 0 } }] });
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries }));
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
}

module.exports = { setup, render };
