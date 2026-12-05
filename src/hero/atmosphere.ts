import { BackSide, Color, Mesh, Scene, ShaderMaterial, SphereGeometry } from 'three'

export const hazeColor = new Color().setRGB(0.58, 0.60, 0.70)

const skyAperture = `
  vec3 stratasHaze(vec3 direction) {
    vec3 morning = normalize(vec3(0.81, 0.18, -0.55));
    float scatter = pow(max(0.0, dot(direction, morning)), 7.0);
    return hazeColor + vec3(0.19, 0.105, 0.026) * scatter;
  }
`

export function createSky() {
  const scene = new Scene()
  const geometry = new SphereGeometry(400, 24, 12)
  const material = new ShaderMaterial({
    side: BackSide,
    depthWrite: false,
    uniforms: { hazeColor: { value: hazeColor } },
    vertexShader: `
      varying vec3 viewDirection;
      void main() {
        viewDirection = position;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }`,
    fragmentShader: `
      uniform vec3 hazeColor;
      varying vec3 viewDirection;
      ${skyAperture}
      void main() {
        vec3 direction = normalize(viewDirection);
        float height = max(direction.y, 0.0);
        vec3 blue = vec3(0.20, 0.29, 0.52);
        vec3 sky = mix(stratasHaze(direction), blue, smoothstep(0.01, 0.62, height));
        vec3 highGlow = vec3(0.08, 0.035, 0.035);
        sky += highGlow * smoothstep(0.07, 0.30, height) * (1.0 - smoothstep(0.35, 0.72, height));
        gl_FragColor = vec4(sky, 1.0);
      }`,
  })
  scene.add(new Mesh(geometry, material))
  return { scene, dispose() { geometry.dispose(); material.dispose() } }
}

export function atmosphere(source: string, detail: boolean) {
  const color = detail
    ? `float distanceToCamera = length(cameraPosition - vWorldPosition);
       float sunlight = max(0.0, dot(normalize(vNormal), normalize(vec3(-0.55, 0.64, 0.49))));
       color.rgb *= mix(vec3(0.90, 0.96, 1.06), vec3(1.22, 1.10, 0.95), sunlight);
       color.rgb = pow(max(vec3(0.0), color.rgb), vec3(0.86));`
    : 'float distanceToCamera = length(cameraPosition - vWorldPosition);'
  const graded = source
    .replace('uniform float distance;', 'uniform float distance;\nuniform vec3 hazeColor;')
    .replace('void main()', `${skyAperture}\nvoid main()`)
    .replace('gl_FragColor = color;', `
      ${color}
      float air = smoothstep(82.0, 475.0, distanceToCamera);
      color.rgb = mix(color.rgb, stratasHaze(normalize(vWorldPosition - cameraPosition)), air);
      gl_FragColor = color;
    `)
  // The detailed mesh carries baked AO. Fog softens the distant tile transition.
  return detail ? graded : graded.replace('const float r = 3.0;', 'const float r = 1.0;')
}
