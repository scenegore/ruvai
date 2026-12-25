// Small effects with known results, for tests/offscreen.rs.
texture2D BackBufferTex : COLOR;
texture2D DepthTex : DEPTH;
sampler2D BackBuffer { Texture = BackBufferTex; };
sampler2D Linear { Texture = BackBufferTex; SRGBTexture = true; };
sampler2D Depth { Texture = DepthTex; };

uniform float3 Tint < ui_type = "color"; > = float3(1.0, 1.0, 1.0);
uniform int Count < source = "framecount"; >;

texture2D Small { Width = BUFFER_WIDTH / 2; Height = BUFFER_HEIGHT / 2; Format = RGBA16F; MipLevels = 6; };
sampler2D SmallS { Texture = Small; };
texture2D Before { Width = BUFFER_WIDTH; Height = BUFFER_HEIGHT; Format = R32F; };
sampler2D BeforeS { Texture = Before; };
texture2D Now { Width = BUFFER_WIDTH; Height = BUFFER_HEIGHT; Format = R32F; };
sampler2D NowS { Texture = Now; };
texture2D Made { Width = BUFFER_WIDTH; Height = BUFFER_HEIGHT; Format = RGBA8; };
sampler2D MadeS { Texture = Made; MinFilter = POINT; MagFilter = POINT; };
storage2D MadeOut { Texture = Made; };
texture2D Card < source = "card.png"; > { Width = 2; Height = 2; Format = RGBA8; };
sampler2D CardS { Texture = Card; MinFilter = POINT; MagFilter = POINT; };

void VS(in uint id : SV_VertexID, out float4 pos : SV_Position, out float2 uv : TEXCOORD)
{
	uv.x = (id == 2) ? 2.0 : 0.0;
	uv.y = (id == 1) ? 2.0 : 0.0;
	pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float4 PlacePS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return float4(uv, pos.y / BUFFER_HEIGHT, 1.0); }
float4 FlipPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(BackBuffer, float2(1.0 - uv.x, uv.y)); }
float4 TintPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return float4(tex2D(BackBuffer, uv).rgb * Tint, 1.0); }
float4 CopyPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(BackBuffer, uv); }
float4 AveragePS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2Dlod(SmallS, float4(uv, 0.0, 5.0)); }
float4 DepthPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(Depth, uv).x * 4.0; }
float4 LinearPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(Linear, uv); }
float4 AddPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return float4(0.0, 0.2, 0.0, 0.0); }
float4 MadePS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(MadeS, uv); }
float4 CardPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(CardS, uv); }
float StepPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return min(tex2D(BeforeS, uv).x + 0.125, 1.0); }
float KeepPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return tex2D(NowS, uv).x; }
float4 HistoryPS(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target { return float4(tex2D(NowS, uv).x, Count > 4 ? 1.0 : 0.0, 0.0, 1.0); }

void MakeCS(uint3 id : SV_DispatchThreadID) { tex2Dstore(MadeOut, id.xy, float4(id.x < 32 ? 1.0 : 0.0, id.y < 16 ? 1.0 : 0.0, 0.0, 1.0)); }

technique Place { pass { VertexShader = VS; PixelShader = PlacePS; } }
technique Flip { pass { VertexShader = VS; PixelShader = FlipPS; } }
technique Tinted { pass { VertexShader = VS; PixelShader = TintPS; } }
technique Average {
	pass { VertexShader = VS; PixelShader = CopyPS; RenderTarget = Small; }
	pass { VertexShader = VS; PixelShader = AveragePS; }
}
technique ShowDepth { pass { VertexShader = VS; PixelShader = DepthPS; } }
technique RoundTrip { pass { VertexShader = VS; PixelShader = LinearPS; SRGBWriteEnable = true; } }
technique Add { pass { VertexShader = VS; PixelShader = AddPS; BlendEnable = true; SrcBlend = ONE; DestBlend = ONE; } }
technique Compute {
	pass { ComputeShader = MakeCS<8, 8>; DispatchSizeX = 8; DispatchSizeY = 4; }
	pass { VertexShader = VS; PixelShader = MadePS; }
}
technique ShowCard { pass { VertexShader = VS; PixelShader = CardPS; } }
technique History {
	pass { VertexShader = VS; PixelShader = StepPS; RenderTarget = Now; }
	pass { VertexShader = VS; PixelShader = KeepPS; RenderTarget = Before; }
	pass { VertexShader = VS; PixelShader = HistoryPS; }
}
