//! Tests for ASTC block decoding: vectors from ARM's `astcenc` reference
//! decoder (`decode_unorm8` output; its HDR profile, clamped, for HDR
//! endpoint modes), void-extent blocks, illegal encodings and fuzzing.

use aiden_color::Rgba8;
use aiden_encoding::hex;

use super::{ERROR, decode};

/// A block and the texels the reference decodes from it.
struct Vector {
	/// Footprint width.
	width:    u8,
	/// Footprint height.
	height:   u8,
	/// Whether to decode as sRGB.
	srgb:     bool,
	/// The block, as hex.
	block:    &'static str,
	/// The expected RGBA texels, row-major, as hex.
	expected: &'static str,
}

/// Blocks `astcenc` wrote for a test image (footprint, partitions, weight
/// encoding) and random blocks covering each color endpoint mode.
const VECTORS: &[Vector] = &[
	// 4x4, 1 partition, RGBA, trit weights.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "5182d7eddf0f165b6fef6494090c819a",
		expected: "cd7fc3c6cd7ed8c5cc7eeac4d28105cccc7eeac4d28105ccd28116ccd1802ccb\
			d28116ccd1802ccbd18042cad08057c9d18042cad08057c9d08069c9cf7f86c8",
	},
	// 4x4, dual plane, RGBA, quint weights.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "2d87a1be3838840c61a381a4833d1001",
		expected: "501c42b0551c44bb5a1c47c75f1c49d1501c51b0551c55bb5a1c5ac75f1c5fd1\
			501c60b0551c65bb5a1c6bc75f1c72d1501c70b0551c77bb5a1c7fc75f1c86d1",
	},
	// 4x4, 3 partitions, RGB, quint weights.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "5210005098d19c2feffed0217111c997",
		expected: "abc040ff23f84eff31eab1ff1cff1cffabffabff38e3e3ff2af180ff1cff1cff\
			abc040ff38c7e3ff2aab9cff31b9bfffabab1cff239c78ff2aab9cff1c8e54ff",
	},
	// 6x6, 2 partitions, RGB, trit weights.
	Vector {
		width:    6,
		height:   6,
		srgb:     false,
		block:    "14690a90d45665125b60a6975c480020",
		expected: "38c71cff801c54ff1c1c54ff1c1c54ff1c1c54ff38c71cff38c71cff1c1c54ff\
			1c1c54ff1c1c54ffe31c54ff38c71cff2ac755ff1c1c54ff1c1c54ffe31c54ff\
			e31c54ff2ac755ff2ac755ff1c1c54ff801c54ffe31c54ff1c1c54ff2ac755ff\
			1cc78eff801c54ff801c54ff1c1c54ff1c1c54ff1cc78eff1cc78eff801c54ff\
			1c1c54ff1c1c54ff1c1c54ff1cc78eff",
	},
	// 6x6, 3 partitions, mixed RGB modes.
	Vector {
		width:    6,
		height:   6,
		srgb:     false,
		block:    "e21024cbc7f386f71148ce34d04329bd",
		expected: "98005affec008dffff0099ffec008dffb9006fff65003cff98005affa40062ff\
			c60076ffd4007fffb9006fff65003cff796093ffc64679ffe53c6fffe03d70ff\
			ba4a7dff666699ff666699ffb34c80ffec396cffec396cffba4a7dff666699ff\
			a3a330ff9c9c10ffb9b99fffc5c5dbffb5b58bff9f9f20ffccccffffa3a330ff\
			b9b99fffbfbfbfffadad64ffbbbbabff",
	},
	// 6x6, dual plane, RGB.
	Vector {
		width:    6,
		height:   6,
		srgb:     false,
		block:    "62045926800138a7b42b74ef3867b4ab",
		expected: "803b5bffc23b5bffe93b5bffe93b5bffaf307aff4d1cafff8022a0ffc222a0ff\
			e9298dffe94b2dffaf4738ff4d356aff800be1ffc20be1ffe911ceffe92c85ff\
			af2e7dff4d2891ff8021a4ffc21ab7ffe91ab7ffe92598ffaf239cff4d1cafff\
			80521affc2404cffe9395fffe93c57ffaf356aff4d22a0ff803b5bffc22891ff\
			e92891ffe94d29ffaf4d29ff4d3b5bff",
	},
	// 8x8, 2 partitions, RGBA and RGB, trit weights.
	Vector {
		width:    8,
		height:   8,
		srgb:     false,
		block:    "558883a3b5e14d494900b956cab2450f",
		expected: "b6db006db6db006db6db6d6db6db6d6d24b692ff24b692ff492492ff492492ff\
			b6db306db6db306db6db6d6db6db9e6d24b692ff24b692ff492492ff492492ff\
			b6db606db6db606db6db6d6db6dbce6d24b692ff24b692ff492492ff492492ff\
			b6db6d6db6db906db6db906db6db976d24b692ff24b692ff492492ff492492ff\
			b6db6d6db6dbb96db6dbb96db6db446d24b692ff24b692ff492492ff492492ff\
			b6db7b6db6dbce6db6dbc06db6db0d6d24b692ff24b692ff492492ff492492ff\
			b6dbab6db6db9e6db6db606db6db3d6d24b692ff24b692ff492492ff492492ff\
			b6dbdb6db6db6d6db6db006db6db6d6d24b692ff24b692ff492492ff492492ff",
	},
	// 8x8, dual plane, RGBA, trit weights.
	Vector {
		width:    8,
		height:   8,
		srgb:     false,
		block:    "2f87ad584001e42ac11202cd2e660200",
		expected: "5e0000af5e0000b95e0000c75e0000d15e0000db5e0000e55e0000f35e0000fd\
			5f0411b05f0513b95f0513c85f0513d25f0516db5f0516e55f0618f35f061afd\
			5f071db060081fba600924c8600924d2600a27db600a29e5600b2cf3600b2efd\
			600b2eb2610d33ba610d35ca610f3ad2610f3ddc611042e5611144f4621249fd\
			610f3db2611042ba621246ca62134bd262144edc621553e5621658f463175cfd\
			621450b0621555ba63175cc863185fd2631964db631a69e5641c6ef3641d73fd\
			631961b0631a66b9631b6bc8641c70d2641e75db641f7ae5652181f3652286fd\
			641e75af641f7ab9652181c7652286d165238bdb652590e5662697f366289cfd",
	},
	// 8x8, 3 partitions, RGB delta and RGB, trit weights.
	Vector {
		width:    8,
		height:   8,
		srgb:     false,
		block:    "35d0a4e14d0f25965eda1341b8a8c000",
		expected: "da9b7cdbda9b7cdbda9b7cdbda9b7cdbda9b7cdbda9b7cdbda9b7cdbffb6926d\
			da9b7cdbda9b7cdbe09f7fcae09f7fcae09f7fcada9b7cdbda9b7cdbf4ae2228\
			da9b7cdbda9b7cdbe5a382bce5a382bce5a382bcda9b7cdbb58119ffeba72148\
			da9b7cdbda9b7cdbeba786abeba786abd6981d8fda9b7cdbda9b7cdbefaa889d\
			b58119ff492449ff348b49ff348b49ff348b49ff492449ff492449ff397449ff\
			492449ff492449ff2ea849ff2ea849ff2ea849ff492449ff492449ff3e5749ff\
			492449ff492449ff29bf49ff29bf49ff29bf49ff492449ff492449ff434049ff\
			492449ff492449ff24db49ff24db49ff24db49ff492449ff492449ff492449ff",
	},
	// 12x12, 1 partition, RGBA, quint weights.
	Vector {
		width:    12,
		height:   12,
		srgb:     false,
		block:    "618229870810bb81fcf65fde65121100",
		expected: "4e0600ab4e0600ab4e0600ab4e0600ab4e0600ab4e0600ab4e0600ab4e0600ab\
			4e0603ac4f080bae500a12af510c1ab14f080bae4f090fae4f090fae500a12af\
			500a12af500a12af500a12af500a12af510c1ab1510d1eb2521029b453112db5\
			500a12af510c1ab1510d1eb2520f25b3521029b4521029b4521029b4521029b4\
			53112db5541235b754143cb8551644ba510c1ab1510e22b3521029b4531231b6\
			541235b7541235b7541338b7541338b754143cb8551644ba56184bbb571a53bd\
			520f25b353112db5541235b754143cb8551540b9551644ba561748bb56184bbb\
			571a53bd571b57be581e62c0591f6ac2531231b6541235b7551540b9551644ba\
			56184bbb571a53bd571b57be581d5ec0591f66c15a206ec35a2275c45b247dc6\
			541338b7551644ba56184bbb571a53bd581c5bbf581e62c0591f6ac25a2171c4\
			5b2379c55c2581c75d288cc95e2a94cb551644ba56194fbc581c5bbf591f66c1\
			5a2171c45b2379c55c2581c75c2788c95d2990ca5e2b97cc5f2c9fcd602ea7cf\
			56194fbc581c5bbf5a206ec35b2379c55c2788c95d2990ca5e2a94cb5f2c9fcd\
			5f2da3ce602faad06131b2d26233bad3581d5ec0591f6ac25b2379c55c2684c8\
			5d2990ca5f2b9bcd5f2da3ce6130aed16132b6d26234bdd46336c5d66438ccd7\
			5a2171c45b247dc65c2788c95e2a94cb5f2b9bcd602faad06131b2d26335c1d5\
			6337c9d66438d0d8653ad8da663cdfdb5c2788c95d2990ca5e2b97cc5f2c9fcd\
			602ea7cf6132b6d26336c5d66539d4d9653bdcda663de3dc673febde6841f2df",
	},
	// 12x12, dual plane, RGBA, trit weights.
	Vector {
		width:    12,
		height:   12,
		srgb:     false,
		block:    "4f87b1028290a1cc0e578e98b9602408",
		expected: "3b1b00833f1b008c471b009b4a1b00a1511b00b0551b00b85d1b00c7611b00cf\
			681b00de6b1b00e4731b00f3771b00fb3b1b0c833f1b0c8c471b0c9b4a1b0ca1\
			511b10b0551b10b85d1b10c7611b14cf681b14de6b1b14e4731b18f3771b18fb\
			3b1b18833f1b1c8c471b209b4a1b20a1511b20b0551b24b85d1b28c7611b28cf\
			681b2cde6b1b2ce4731b30f3771b30fb3b1b24833f1b288c471b289b4a1b2ca1\
			511b30b0551b34b85d1b38c7611b38cf681b40de6b1b44e4731b44f3771b48fb\
			3b1b30833f1b308c471b389b4a1b38a1511b40b0551b44b85d1b48c7611b4ccf\
			681b54de6b1b54e4731b5cf3771b5cfb3b1b3c833f1b408c471b489b4a1b4ca1\
			511b50b0551b58b85d1b5cc7611b60cf681b68de6b1b6ce4731b74f3771b78fb\
			3b1b48833f1b4c8c471b549b4a1b58a1511b60b0551b64b85d1b6cc7611b70cf\
			681b7cde6b1b7ce4731b83f3771b8bfb3b1b54833f1b5c8c471b649b4a1b68a1\
			511b74b0551b78b85d1b80c7611b83cf681b8fde6b1b93e4731b9ff3771ba3fb\
			3b1b60833f1b688c471b749b4a1b78a1511b80b0551b87b85d1b93c7611b97cf\
			681b9fde6b1ba7e4731bb3f3771bb7fb3b1b6c833f1b748c471b809b4a1b83a1\
			511b8fb0551b97b85d1ba3c7611ba7cf681bb3de6b1bbbe4731bc7f3771bcbfb\
			3b1b7c833f1b838c471b8f9b4a1b97a1511ba3b0551ba7b85d1bb7c7611bbfcf\
			681bcbde6b1bcfe4731bdbf3771be3fb3b1b87833f1b8f8c471b9b9b4a1ba3a1\
			511bb3b0551bb7b85d1bc7c7611bcfcf681bdbde6b1be3e4731beff3771bf7fb",
	},
	// 12x12, 3 partitions, RGB, trit weights.
	Vector {
		width:    12,
		height:   12,
		srgb:     false,
		block:    "8ff07950848faa88db8cbee91a48f59a",
		expected: "1cff71ff1cfb71ff1cf772ffc7f358ffc7ef59ffc7eb5bffc7e35dffc7e35dff\
			54db79ff1cd775ff1cd376ff1ccf76ff1cff71ff1cff71ff1cfb71ffc7fb55ff\
			c7f757ffc7f757ffc7f358ffc7f358ff54ef75ff1cef73ff1ceb73ff1ceb73ff\
			1cf772ff1cf772ff1cf772ffc7f757ffc7f757ffc7f757ffc7f757ffc7f757ff\
			54f773ff1cf772ff1cf772ff1cf772ff1cbf78ff1cbf78ff1cbf78ffc7bf6aff\
			c7bf6affc7bf6affc7bf6affc7bf6aff54bf80ff1cbf78ff1cbf78ff1cbf78ff\
			1c877fff1c877fff1c877fffc7877dffc7877dffc7877dffc7877dffc7877dff\
			54878cff1c877fff1c877fff1c877fff1c4c85ff1c4c85ff1c4c85ffc74c91ff\
			c74c91ffc74c91ffc74c91ffc74c91ff544c9aff1c4c85ff1c4c85ff1c4c85ff\
			1c248aff1c248aff1c248affc7249fffc7249fffc7249fffc7249fffc7249fff\
			5424a3ff1c248aff1c248aff1c248aff1c088dff1c088dff1c088dffc708a8ff\
			c708a8ffc708a8ffc708a8ffc708a8ff5408a9ff1c088dff1c088dff1c088dff\
			1c148cff1c148cff1c148cffc714a4ffc714a4ffc714a4ffc714a4ffc714a4ff\
			5414a7ff1c148cff1c148cff1c148cff1c2c89ff1c2c89ff1c2c89ffc72c9cff\
			c72c9cffc72c9cffc72c9cffc72c9cff542ca1ff1c2c89ff1c2c89ff1c2c89ff\
			1c6083ff1c6083ff1c6083ffc7608affc7608affc7608affc7608affc7608aff\
			546095ff1c6083ff1c6083ff1c6083ff1c9b7cff1c9b7cff1c9b7cffc79b76ff\
			c79b76ffc79b76ffc79b76ffc79b76ff549b88ff1c9b7cff1c9b7cff1c9b7cff",
	},
	// 4x4, 1 partition, RGBA, trit weights, sRGB.
	Vector {
		width:    4,
		height:   4,
		srgb:     true,
		block:    "5182d7eddf0f165b6fef6494090c819a",
		expected: "cd7fc3c5cc7ed8c5cc7eeac4d28105cccc7eeac4d28105ccd28117cbd1802ccb\
			d28117cbd1802ccbd08042cad08057c9d08042cad08057c9cf8069c9cf7f86c8",
	},
	// mode 0: luminance.
	Vector {
		width:    5,
		height:   4,
		srgb:     false,
		block:    "920056b9c9bb6694cb15026c166c751b",
		expected: "abababffd0d0d0ffc4c4c4ffd0d0d0ffdcdcdcffb3b3b3ffccccccffc8c8c8ff\
			ccccccffd1d1d1ffbcbcbcffc8c8c8ffccccccffc8c8c8ffc3c3c3ffc4c4c4ff\
			c4c4c4ffd0d0d0ffc4c4c4ffb7b7b7ff",
	},
	// mode 1: luminance delta.
	Vector {
		width:    10,
		height:   6,
		srgb:     false,
		block:    "de23ee95ed71aaadab2898df235dd90c",
		expected: "fefefefffefefeffffffffffffffffffffffffffffffffffffffffffffffffff\
			fffffffffffffffffefefefffefefefffefefefffefefeffffffffffffffffff\
			fffffffffffffffffefefefffefefefffefefefffefefefffefefefffefefeff\
			fefefefffefefefffefefefffefefefffefefefffefefeffffffffffffffffff\
			ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff\
			ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff\
			fefefefffefefeffffffffffffffffffffffffffffffffffffffffffffffffff\
			fffffffffefefefffefefefffefefeff",
	},
	// mode 4: luminance alpha.
	Vector {
		width:    10,
		height:   6,
		srgb:     false,
		block:    "5d806acad33cb026e8e7d6de22ca05b0",
		expected: "8d8d8d43a9a9a938cacaca29e5e5e51ee5e5e51ee5e5e51ee5e5e51eaeaeae35\
			6c6c6c5135353569353535693535356935353569353535693535356935353569\
			353535693535356935353569353535698d8d8d438d8d8d438d8d8d438d8d8d43\
			7171714f5050505d353535695050505d7171714f8d8d8d43e5e5e51ee5e5e51e\
			e5e5e51ee5e5e51eaeaeae356c6c6c5135353569353535693535356935353569\
			8d8d8d437171714f5050505d353535696c6c6c51aeaeae35e5e5e51eaeaeae35\
			6c6c6c5135353569e5e5e51ecacaca29a9a9a9388d8d8d43a9a9a938cacaca29\
			e5e5e51eaeaeae356c6c6c5135353569",
	},
	// mode 5: luminance alpha delta.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "1da72e0881510251e8c4ba3440683074",
		expected: "8c8c8c658c8c8c658d8b8b648d8b8b638c8b8b648c8b8b648c8b8b638c8b8b63\
			8d8b8b638c8b8b638c8b8b638c8b8b638d8b8b618c8b8b628c8b8b638b8b8b63",
	},
	// mode 6: RGB scale.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "ddc7a4799ee9761bdf2e2f3b530612e3",
		expected: "26b387ff209671ff1c8665ff1a7b5dff29c393ff23a77dff24a980ff2bcb99ff\
			24ac82ff22a078ff209872ff1f926eff1b8262ff1f926eff22a078ff24ac82ff",
	},
	// mode 8: RGB.
	Vector {
		width:    5,
		height:   4,
		srgb:     false,
		block:    "c20225d217d15d13cd9b9560a25fb3b4",
		expected: "6c914eff72ad99ff6c914eff6c9354ff6e9862ff6b8c42ff70a585ff71a78bff\
			70a37eff73b1a5ff6e9b69ff6e9862ff6e9b69ff6c914eff71aa93ff6d965cff\
			6f9d6fff6c9354ff6e9862ff6d965cff",
	},
	// mode 9: RGB delta.
	Vector {
		width:    6,
		height:   5,
		srgb:     false,
		block:    "9226ab6743cd03dca5af0c9b633017d7",
		expected: "a85264ffa85364ffa8526cffa8516cffa85162ffa8525dffa85162ffa85265ff\
			a8526affa8516cffa85265ffa85261ffa85161ffa85268ffa85269ffa85169ff\
			a85268ffa85265ffa8515fffa85269ffa85167ffa85269ffa8526bffa85269ff\
			a8515effa8516bffa85166ffa85267ffa8526fffa8526dff",
	},
	// mode 10: RGB scale alpha.
	Vector {
		width:    6,
		height:   5,
		srgb:     false,
		block:    "5340699a2241fee58569ebb92d4c58dd",
		expected: "192547fa2a3e75f52d437ff4192547fa1a274bfa273a6df610172dfd1d2b51f9\
			233463f71f2e57f8182343fa131c35fc16213ffb20305bf8273a6df6273a6df6\
			233463f71d2b51f91b294df9283c71f62e4481f42c427df42c427df42d437ff4\
			0c1224fe253667f7324a8bf3293d73f6293d73f62d437ff4",
	},
	// mode 12: RGBA.
	Vector {
		width:    8,
		height:   5,
		srgb:     false,
		block:    "4f85e72c237bd5bb782b2e1a34623d56",
		expected: "8396b334899baf4690a2aa5e96a7a6709baca180a1b19d92a9b999adaebd94bc\
			9cadb38399aaaf7b99aaaa7b9aaba67d98a9a17699aa9d7894a6996b96a79470\
			94a5896894a6906b97a89f7398a9a67699aaac7899aab37b99aab87899aac07b\
			8094642c84976a378a9d854c8ea08e5692a49f6395a7a66e9aabb57d9eafc78a\
			798d77157b8f751c80936f2a82956c3185986839879a66418b9e614e8ea05d56",
	},
	// mode 13: RGBA delta.
	Vector {
		width:    5,
		height:   4,
		srgb:     false,
		block:    "9da7b1c10b7bf7c658110645ee87e1c2",
		expected: "908639578f8738578f8737578f86385790863957908439578f8538578e853757\
			8e8637578f863757908139578f8238578e8337578d8536588d873658907f3957\
			8f8038578d8036588d8435588c873458",
	},
	// 4 partitions.
	Vector {
		width:    8,
		height:   5,
		srgb:     false,
		block:    "357817ca24281d8598362043f2a24db8",
		expected: "1f1f1f8b2e2e2e7f7f7f7f0b6161610be2e2e20be2e2e20bc5c5c5001f1f1f8b\
			1f1f1f8b262626857777770b6868680bd4d4d405e2e2e20bc5c5c50017171790\
			1f1f1f8b1f1f1f8b7070700b7070700bc5c5c500e2e2e20bc5c5c50010101096\
			26262685171717906868680b7777770bd4d4d405d4d4d405c5c5c50010101096\
			2e2e2e7f101010966161610b7f7f7f0be2e2e20bc5c5c500c5c5c50010101096",
	},
	// HDR mode 2, clamped.
	Vector {
		width:    10,
		height:   6,
		srgb:     false,
		block:    "33441a5dc85955105c505c0b3029b8ee",
		expected: "ffffffffffffffffffffffff98ff98ff213721ff060406ff010001ff060206ff\
			210b21ff983198ffff37ffff983198ff312b31ff122112ff0f140fff090709ff\
			080408ff170617ff510951ffe00ee0ff5d045dff1a031aff050205ff010201ff\
			040404ff141214ff3f313fff771477ffe006e0ffff03ffff1d011dff080108ff\
			020102ff000100ff020402ff121212ff5d315dff770f77ff980498ffc701c7ff\
			0b010bff040304ff010801ff001200ff020c02ff080608ff210421ff210221ff\
			1a011aff1a011aff040104ff020602ff012101ff009800ff011a01ff050305ff\
			0e000eff090009ff060006ff040004ff",
	},
	// HDR mode 3, clamped.
	Vector {
		width:    4,
		height:   4,
		srgb:     false,
		block:    "5e6350973c971f9aaafa4afeee4668e5",
		expected: "060606ff060606ff060606ff060606ff060606ff050505ff050505ff050505ff\
			050505ff050505ff060606ff060606ff060606ff060606ff060606ff050505ff",
	},
	// HDR mode 7, clamped.
	Vector {
		width:    8,
		height:   5,
		srgb:     false,
		block:    "dfe314e0d129e0e3d62ac6715f405096",
		expected: "000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff",
	},
	// HDR mode 11, clamped.
	Vector {
		width:    6,
		height:   5,
		srgb:     false,
		block:    "52645b6629e2435fc82a01278c767647",
		expected: "030511ff0a0818ff110b1fff0c102cff0d091bff13030aff0c030cff07040cff\
			05050fff05091cff0a0819ff1d040fff080511ff05030aff040209ff06040eff\
			08050fff0e040dff050a1dff06030bff070207ff0b030aff09040cff06040dff\
			0b0a1dff16030bff1e0207ff15040eff0c0715ff060a1dff",
	},
	// HDR mode 14, clamped.
	Vector {
		width:    6,
		height:   5,
		srgb:     false,
		block:    "eec5e10b82e0f75cdd6c139f21f76c5c",
		expected: "ff02ffa99402ffa52b02ffa02b02ff9f9402ffa1ff02ffa31902ff9e1902ffa4\
			1902ffab2b02ffae9402ffaeff02ffaeff02ffa3ff02ffa5ff02ffa8ff02ffa9\
			ff02ffa9ff02ffa91902ffaeff02ffacff02ffaaff02ffaaff02ffacff02ffae\
			ff02ffa39402ffa12b02ff9f1902ffa01902ffa51902ffa9",
	},
	// HDR mode 15, clamped.
	Vector {
		width:    8,
		height:   5,
		srgb:     false,
		block:    "42e2d76e1236e1d5fe96c37db12f58a4",
		expected: "000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff\
			000000ff000000ff000000ff000000ff000000ff000000ff000000ff000000ff",
	},
];

/// Parses a block from hex.
fn block(text: &str) -> [u8; 16] {
	hex::decode_array(text.as_bytes()).unwrap()
}

/// Decodes `block` at a `width`×`height` footprint.
fn run(block: &[u8; 16], width: u8, height: u8, srgb: bool) -> Vec<Rgba8> {
	let mut out = vec![Rgba8([1, 2, 3, 4]); usize::from(width) * usize::from(height)];
	decode(block, width, height, srgb, &mut out);
	out
}

#[test]
fn matches_reference_decoder() {
	for (i, vector) in VECTORS.iter().enumerate() {
		let out = run(&block(vector.block), vector.width, vector.height, vector.srgb);
		let bytes: Vec<u8> = out.iter().flat_map(|texel| texel.0).collect();
		let expected = hex::decode(vector.expected.as_bytes()).unwrap();
		assert_eq!(bytes, expected, "vector {i}: {}", vector.block);
	}
}

#[test]
fn void_extent_is_constant() {
	let ldr = block("fcfdffffffffffff3412cdab0000ffff");
	assert!(
		run(&ldr, 6, 6, false)
			.iter()
			.all(|&texel| texel == Rgba8([0x12, 0xab, 0, 0xff]))
	);
	assert!(
		run(&ldr, 12, 10, true)
			.iter()
			.all(|&texel| texel == Rgba8([0x12, 0xab, 0, 0xff]))
	);
	// Half floats 0.5, 4.0, -1.0 and 1.0 clamp to 0..=1.
	let hdr = block(
		"fcffffffffffffff00380044 00bc003c"
			.replace(' ', "")
			.as_str(),
	);
	assert!(
		run(&hdr, 4, 4, false)
			.iter()
			.all(|&texel| texel == Rgba8([128, 255, 0, 255]))
	);
	// Extents other than all ones still decode the constant color.
	let extent = block("fc0d00c84001400600fe0000ff010080");
	let texels = run(&extent, 8, 8, false);
	assert!(
		texels
			.iter()
			.all(|&texel| texel == Rgba8([0xfe, 0, 1, 0x80]))
	);
}

#[test]
fn illegal_blocks_are_magenta() {
	for (text, width, height) in [
		// Reserved block mode.
		("00000000000000000000000000000000", 4, 4),
		// Void extent with its reserved bits clear.
		("fcf1ffffffffffff3412cdab0000ffff", 6, 6),
		// Void extent with empty extents.
		("fc0d0000000000003412cdab0000ffff", 6, 6),
		// A 12x12 block's weight grid is larger than 4x4.
		("618229870810bb81fcf65fde65121100", 4, 4),
		// Dual plane with 4 partitions.
		("2f9fad584001e42ac11202cd2e660200", 8, 8),
		// Footprints outside 4..=12.
		("5182d7eddf0f165b6fef6494090c819a", 3, 4),
		("5182d7eddf0f165b6fef6494090c819a", 4, 13),
	] {
		let out = run(&block(text), width, height, false);
		assert!(out.iter().all(|&texel| texel == ERROR), "{text} at {width}x{height}");
	}
}

#[test]
fn short_output_is_filled_in_part() {
	let mut out = [Rgba8::default(); 5];
	decode(&block(VECTORS[0].block), 4, 4, false, &mut out);
	assert_eq!(out[0].0.to_vec(), hex::decode(VECTORS[0].expected.as_bytes()).unwrap()[..4]);
}

#[test]
fn random_blocks_never_panic() {
	let mut state = 0x9e37_79b9_7f4a_7c15_u64;
	let mut out = [Rgba8::default(); 144];
	for i in 0..200_000_u32 {
		let mut block = [0; 16];
		for byte in &mut block {
			state = state
				.wrapping_mul(6_364_136_223_846_793_005)
				.wrapping_add(1_442_695_040_888_963_407);
			*byte = (state >> 56) as u8;
		}
		// Bias some blocks to void extents.
		if i % 8 == 0 {
			block[0] = 0xfc;
			block[1] |= 0x0d;
		}
		let width = 4 + (i % 9) as u8;
		let height = 4 + (i / 9 % 9) as u8;
		let texels = usize::from(width) * usize::from(height);
		decode(&block, width, height, i % 2 == 0, &mut out[..texels]);
	}
}
